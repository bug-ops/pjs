/**
 * HTTP Transport - speaks the shipped pjs-core REST routes.
 *
 * One stream at a time: `POST /pjs/sessions/{id}/streams` with the document,
 * `POST .../start`, `POST .../generate-frames` (which fills the frame store and
 * completes the stream), then `GET .../frames/stream` read line by line as
 * NDJSON: a Skeleton frame, Patch frames and a Complete frame. A stream that
 * fails or is dropped before its frames exist is cancelled, and `disconnect()`
 * closes the session. There is no automatic reconnection.
 */

import { field } from './json-record.js';
import { StreamByteBudget } from './limits.js';
import { ConnectResult, isShutdownMarker, StreamOptions, Transport } from './base.js';
import { CompleteFrame, Frame, FrameType, JsonValue, PJSError, PJSErrorType } from '../types/index.js';

const CLIENT_INFO = 'pjs-js-client';

/** Longest `disconnect()` waits for the server to acknowledge the session close. */
const CLOSE_TIMEOUT_MS = 5000;

/** Largest error response body read for its `error` text. */
const MAX_ERROR_BODY_BYTES = 16 * 1024;

/** Longest wait for that body: the frame `GET` has no request timeout of its own. */
const ERROR_BODY_TIMEOUT_MS = 1000;

/** Statuses that refuse the request's content, so repeating it cannot succeed. */
const INPUT_REFUSALS: ReadonlySet<number> = new Set([400, 413, 422]);

/** Most patch frames one generate request may ask for (`MAX_FRAMES_PER_REQUEST`). */
const MAX_FRAMES = 1000;

function frameTypeOf(value: unknown): unknown {
  return field(value, 'frame_type');
}

/**
 * Counts the frames of one stream and checks that the response holds all of
 * it: a Skeleton frame first, `expectedFrames` frames and a Complete frame.
 * The emitted Complete frame carries `total_frames`, which is what `PJSClient`
 * reports as `totalFrames`.
 */
export class FrameLedger {
  private serverFrames = 0;
  private skeleton = false;
  private complete = false;

  constructor(
    private readonly expectedFrames: number | undefined,
    private readonly emit: (frame: Frame) => void
  ) {}

  /** True once the Complete frame was emitted. */
  get completed(): boolean {
    return this.complete;
  }

  /** Throws a `ConnectionError` when `frame` shows that earlier frames are missing. */
  requireInOrder(frame: unknown): void {
    const type = frameTypeOf(frame);
    if (type !== FrameType.Patch && type !== FrameType.Complete) return;
    if (!this.skeleton) {
      throw truncated(`${type} frame before the Skeleton frame`);
    }
    if (type === FrameType.Complete) {
      this.requireCount(this.serverFrames + 1);
    }
  }

  /** Emits one server frame; frames of an unknown shape pass through for the client to reject. */
  push(frame: unknown): void {
    const type = frameTypeOf(frame);
    if (type !== FrameType.Skeleton && type !== FrameType.Patch && type !== FrameType.Complete) {
      this.emit(frame as Frame); // validated by PJSClient before use
      return;
    }
    this.serverFrames++;
    if (type === FrameType.Skeleton) {
      this.skeleton = true;
    }
    if (type === FrameType.Complete) {
      this.complete = true;
      this.emit({ ...(frame as CompleteFrame), total_frames: this.serverFrames });
      return;
    }
    this.emit(frame as Frame); // a Skeleton or Patch frame; PJSClient validates the rest
  }

  /** Throws a `ConnectionError` unless the body that just ended held the whole stream. */
  finish(): void {
    if (this.complete) return;
    this.requireCount(this.serverFrames);
    throw truncated('no Complete frame');
  }

  private requireCount(received: number): void {
    if (this.expectedFrames !== undefined && received < this.expectedFrames) {
      throw truncated(`received ${received} of ${this.expectedFrames} frames`);
    }
  }
}

function truncated(reason: string): PJSError {
  return new PJSError(PJSErrorType.ConnectionError, `Stream truncated: ${reason}`);
}

/** The `context` of the `PJSError` for a failed HTTP response. */
export interface HttpFailureContext {
  readonly status: number;
  /**
   * The server's `error` text, when the body carries one within 16 KiB and
   * 1 s. Untrusted input: escape it before rendering or logging it.
   */
  readonly serverError?: string;
  /** The `Retry-After` header as sent. */
  readonly retryAfter?: string;
}

/** Reads the `error` string of a failed response's JSON body, bounded in size and time. */
async function readServerError(response: Response, timeoutMs: number): Promise<string | undefined> {
  const reader = response.body?.getReader();
  if (!reader) return undefined;
  // Ends a pending `read()`. Not awaited: a stalled source may never settle its cancel.
  const discard = (): void => void reader.cancel().catch(() => undefined);
  const timer = setTimeout(discard, timeoutMs);
  const budget = new StreamByteBudget(MAX_ERROR_BODY_BYTES);
  const decoder = new TextDecoder();
  let text = '';
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!budget.consume(value.byteLength)) {
        discard();
        return undefined;
      }
      text += decoder.decode(value, { stream: true });
    }
    const error = field(JSON.parse(text + decoder.decode()), 'error');
    return typeof error === 'string' ? error : undefined;
  } catch {
    // An unreadable or non-JSON body leaves the status as the whole report.
    return undefined;
  } finally {
    clearTimeout(timer);
    reader.releaseLock();
  }
}

/** A stream that exists on the server and whose frames can be read. */
export interface StreamTarget {
  readonly streamId: string;
  /** `GET .../frames/stream` with the priority filter and any caller query parameters. */
  readonly url: URL;
  /** Frames the server generated, when it reported them. */
  readonly expectedFrames: number | undefined;
}

/** Consumes the lines of one frame response. */
export interface LineHandler {
  /** Handles one line without its newline; returns true when nothing more must be read. */
  line(text: string): boolean;
  /** Handles the unterminated rest of a body that ended cleanly; returns true as {@link line} does. */
  end(rest: string): boolean;
}

/** The stream the transport is currently driving. */
interface ActiveStream {
  readonly controller: AbortController;
  readonly reject: (error: PJSError) => void;
}

/**
 * HTTP transport implementation.
 *
 * Requires `globalThis.fetch` (browsers, Node 22+).
 *
 * @experimental The transport surface may change before it is declared stable.
 */
export class HttpTransport extends Transport {
  private active?: ActiveStream;
  private sessionId?: string;
  /** `Accept` header of the frame read. */
  protected readonly accept: string = 'application/x-ndjson';

  async connect(): Promise<ConnectResult> {
    try {
      const data = await this.requestJson(`${this.config.baseUrl}/pjs/sessions`, { client_info: CLIENT_INFO });
      const sessionId = field(data, 'session_id');
      if (typeof sessionId !== 'string') {
        throw new PJSError(PJSErrorType.ProtocolError, 'Session response has no session_id');
      }
      this.isConnected = true;
      this.sessionId = sessionId;
      return { sessionId };
    } catch (error) {
      if (error instanceof PJSError) {
        throw error;
      }

      throw new PJSError(
        PJSErrorType.ConnectionError,
        'Failed to connect via HTTP',
        undefined,
        error as Error
      );
    }
  }

  /** Drops the active stream and closes the server session (best effort). */
  async disconnect(): Promise<void> {
    this.endActive(new PJSError(PJSErrorType.ConnectionError, 'Client disconnected'));
    this.isConnected = false;
    const sessionId = this.sessionId;
    this.sessionId = undefined;
    if (sessionId !== undefined) {
      const timeout = Math.min(this.config.timeout, CLOSE_TIMEOUT_MS);
      await this.release(`${this.sessionUrl(sessionId)}/close`, this.config.headers, timeout);
    }
  }

  /**
   * Streams `options.data` through the server. `endpoint` is ignored: the
   * routes are fixed. Resolves when the page is read; a later call rejects
   * this one with a `StreamError`.
   */
  async startStream(_endpoint: string, options: StreamOptions): Promise<void> {
    if (!this.isConnected) {
      throw new PJSError(PJSErrorType.ConnectionError, 'Transport not connected');
    }
    if (options.data === undefined) {
      throw new PJSError(
        PJSErrorType.ConfigurationError,
        'The HTTP transport requires StreamOptions.data (the document to stream)'
      );
    }

    this.endActive(new PJSError(PJSErrorType.StreamError, 'Stream superseded'));
    const controller = new AbortController();
    const ended = new Promise<never>((_, reject) => {
      this.active = { controller, reject };
    });

    try {
      await Promise.race([this.runStream(options.data, options, controller.signal), ended]);
    } catch (error) {
      if (controller.signal.aborted) {
        throw error;
      }
      const failure = error instanceof PJSError
        ? error
        : new PJSError(
          PJSErrorType.ConnectionError,
          'Failed to start HTTP stream',
          { sessionId: options.sessionId },
          error as Error
        );
      this.emitError(failure);
      throw failure;
    } finally {
      if (this.active?.controller === controller) {
        this.active = undefined;
      }
    }
  }

  async stopStream(): Promise<void> {
    this.endActive(new PJSError(PJSErrorType.StreamError, 'Stream stopped'));
  }

  /** Handles the response as NDJSON: one frame or shutdown marker per line. */
  protected createLineHandler(ledger: FrameLedger): LineHandler {
    const record = (text: string): boolean => {
      if (!text.trim()) return false;
      const parsed = this.parseFrame(text);
      if (isShutdownMarker(parsed)) {
        this.emitShutdown();
        return true;
      }
      this.acceptFrame(ledger, parsed);
      return false;
    };
    return { line: record, end: record };
  }

  /** Parses one frame text; an unparsable one is reported and fails the stream. */
  protected parseFrame(text: string): unknown {
    try {
      return JSON.parse(text) as unknown;
    } catch (error) {
      this.emitParseError(text, error as Error);
      throw new PJSError(PJSErrorType.ConnectionError, 'Unparsable frame in response', undefined, error as Error);
    }
  }

  /** Hands a parsed frame to `ledger`; a frame that shows a gap fails the stream. */
  protected acceptFrame(ledger: FrameLedger, frame: unknown): void {
    ledger.requireInOrder(frame);
    try {
      ledger.push(frame);
    } catch (error) {
      this.emitParseError(JSON.stringify(frame), error as Error);
    }
  }

  private emitParseError(line: string, cause: Error): void {
    this.emitError(new PJSError(PJSErrorType.ParseError, 'Failed to parse frame', { line }, cause));
  }

  private async runStream(data: JsonValue, options: StreamOptions, signal: AbortSignal): Promise<void> {
    const target = await this.prepareStream(data, options, signal);
    const ledger = new FrameLedger(target.expectedFrames, (frame) => this.emitFrame(frame));
    await this.readFrames(target, ledger, options, signal);
  }

  /** Reads the frames of `target` and emits them through `ledger`; settles when the page is read. */
  private async readFrames(
    target: StreamTarget,
    ledger: FrameLedger,
    options: StreamOptions,
    signal: AbortSignal
  ): Promise<void> {
    const response = await this.makeRequest(target.url.toString(), {
      method: 'GET',
      headers: { 'Accept': this.accept, ...this.config.headers, ...options.headers },
      // Not a `Cache-Control` header: the server's CORS allow list does not include it.
      cache: 'no-store',
      signal
    });
    await this.ensureOk(response);
    await this.processStreamingResponse(response, ledger, signal);
  }

  /** Creates and starts the stream, then asks the server to generate its frames. */
  private async prepareStream(data: JsonValue, options: StreamOptions, signal: AbortSignal): Promise<StreamTarget> {
    const headers = { ...this.config.headers, ...options.headers };
    const streams = `${this.sessionUrl(options.sessionId)}/streams`;

    // Not aborted with the stream: without the returned id the new server stream could not be cancelled.
    const created = await this.requestJson(streams, { data }, headers);
    const streamId = field(created, 'stream_id');
    if (typeof streamId !== 'string') {
      throw new PJSError(PJSErrorType.ProtocolError, 'Stream response has no stream_id');
    }

    const stream = `${streams}/${encodeURIComponent(streamId)}`;
    let generated: unknown;
    try {
      signal.throwIfAborted();
      await this.requestJson(`${stream}/start`, undefined, headers, signal);
      generated = await this.requestJson(
        `${stream}/generate-frames`,
        { priority_threshold: this.config.priorityThreshold, max_frames: MAX_FRAMES },
        headers,
        signal
      );
    } catch (error) {
      // Generation completes the stream; until then it holds one of the session's stream slots.
      void this.release(`${stream}/cancel`, headers); // never rejects
      throw error;
    }

    const url = new URL(`${stream}/frames/stream`);
    url.searchParams.set('priority', String(this.config.priorityThreshold));
    Object.entries(options.queryParams ?? {}).forEach(([key, value]) => url.searchParams.set(key, value));
    const frameCount = field(generated, 'frame_count');
    return { streamId, url, expectedFrames: typeof frameCount === 'number' ? frameCount : undefined };
  }

  private sessionUrl(sessionId: string): string {
    return `${this.config.baseUrl}/pjs/sessions/${encodeURIComponent(sessionId)}`;
  }

  /** Best-effort `POST` that frees server state; a failure is only logged under `debug`. */
  private async release(url: string, headers: Record<string, string>, timeout = this.config.timeout): Promise<void> {
    try {
      await this.ensureOk(await this.makeRequest(url, {
        method: 'POST',
        headers,
        signal: AbortSignal.timeout(timeout)
      }));
    } catch (error) {
      if (this.config.debug) console.log('[PJS HTTP] Release failed:', { url, error });
    }
  }

  /** Rejects the active stream with `error` and aborts its requests; no-op without one. */
  private endActive(error: PJSError): void {
    const stream = this.active;
    this.active = undefined;
    if (stream) {
      stream.reject(error);
      stream.controller.abort();
    }
  }

  private async requestJson(
    url: string,
    body: unknown,
    headers: Record<string, string> = this.config.headers,
    signal?: AbortSignal
  ): Promise<unknown> {
    const timeout = AbortSignal.timeout(this.config.timeout);
    const response = await this.makeRequest(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', ...headers },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout
    });
    await this.ensureOk(response);
    return response.json() as Promise<unknown>;
  }

  /**
   * Throws for a failed response: `ValidationError` for a refused input,
   * `ConnectionError` otherwise, with a {@link HttpFailureContext}.
   */
  private async ensureOk(response: Response): Promise<void> {
    if (response.ok) return;
    const serverError = await readServerError(response, Math.min(this.config.timeout, ERROR_BODY_TIMEOUT_MS));
    const context: HttpFailureContext = {
      status: response.status,
      serverError,
      retryAfter: response.headers.get('Retry-After') ?? undefined
    };
    const status = `HTTP ${response.status}: ${response.statusText}`;
    throw new PJSError(
      INPUT_REFUSALS.has(response.status) ? PJSErrorType.ValidationError : PJSErrorType.ConnectionError,
      serverError === undefined ? status : `${status} - ${serverError.replace(/\p{Cc}+/gu, ' ')}`,
      context
    );
  }

  private async makeRequest(url: string, options: RequestInit): Promise<Response> {
    if (this.config.debug) {
      console.log('[PJS HTTP] Making request:', { url, method: options.method });
    }

    return fetch(url, options);
  }

  private async processStreamingResponse(
    response: Response,
    ledger: FrameLedger,
    signal: AbortSignal
  ): Promise<void> {
    const reader = response.body?.getReader();
    if (!reader) {
      throw new PJSError(
        PJSErrorType.ConnectionError,
        'Response body is not readable'
      );
    }

    const handler = this.createLineHandler(ledger);
    const budget = new StreamByteBudget(this.config.maxStreamBytes);
    const decoder = new TextDecoder();
    // Never holds a newline: complete lines are consumed as they arrive, so each chunk is scanned once.
    let buffer = '';
    let drained = false;

    try {
      while (true) {
        const { done, value } = await reader.read();

        if (done) {
          drained = true;
          break;
        }

        if (!budget.consume(value.byteLength)) {
          throw new PJSError(PJSErrorType.ProtocolError, budget.overflowMessage);
        }

        const chunk = decoder.decode(value, { stream: true });
        let lineStart = 0;
        let newline = chunk.indexOf('\n');
        while (newline !== -1) {
          const line = buffer + chunk.slice(lineStart, newline);
          buffer = '';
          lineStart = newline + 1;
          // A frame listener may have stopped or superseded the stream.
          if (handler.line(line) || signal.aborted) return;
          newline = chunk.indexOf('\n', lineStart);
        }
        buffer += chunk.slice(lineStart);
      }

      if (handler.end(buffer + decoder.decode()) || signal.aborted) return;
      ledger.finish();

    } finally {
      if (!drained) {
        // Releases the connection; a body that already errored rejects with the reason that is propagating.
        await reader.cancel().catch((error: unknown) => {
          if (this.config.debug) console.log('[PJS HTTP] Response body cancel failed:', error);
        });
      }
      reader.releaseLock();
    }
  }
}
