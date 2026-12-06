/**
 * HTTP Transport - speaks the shipped pjs-core REST routes.
 *
 * One stream at a time: `POST /pjs/sessions/{id}/streams` with the document,
 * `POST .../start`, `POST .../generate-frames` (which fills the frame store),
 * then `GET .../frames/stream` read line by line as NDJSON. The server serves
 * patch frames only, so the transport synthesizes the Skeleton and Complete frames the
 * client expects. There is no automatic reconnection.
 */

import { field } from './json-record.js';
import { StreamByteBudget } from './limits.js';
import { ConnectResult, isShutdownMarker, StreamOptions, Transport } from './base.js';
import { CompleteFrame, Frame, FrameType, JsonValue, PJSError, PJSErrorType, Priority } from '../types/index.js';

const CLIENT_INFO = 'pjs-js-client';

/** Largest frame page the server serves (`MAX_FRAMES_PER_REQUEST`). */
const MAX_FRAMES = 1000;

function frameTypeOf(value: unknown): unknown {
  return field(value, 'frame_type');
}

/**
 * Counts the frames of one stream and fills in what the server page lacks.
 *
 * The REST page holds patch frames only. A Skeleton frame is emitted before
 * the first non-skeleton frame and a Complete frame at {@link finish}, unless
 * the server sent them. The Complete frame carries `total_frames` = skeleton
 * + patches + complete, which is what `PJSClient` reports as `totalFrames`.
 */
export class FrameLedger {
  private emitted = 0;
  private skeleton = false;
  private complete = false;
  private serverFrames = 0;

  constructor(
    private readonly streamId: string,
    private readonly expectedFrames: number | undefined,
    private readonly emit: (frame: Frame) => void
  ) {}

  /**
   * Throws a `ConnectionError` when fewer frames than the server generated
   * arrived, counting `pending` frames about to be pushed.
   */
  requireWhole(pending = 0): void {
    const received = this.serverFrames + pending;
    if (this.expectedFrames !== undefined && received < this.expectedFrames) {
      throw new PJSError(
        PJSErrorType.ConnectionError,
        `Stream truncated: received ${received} of ${this.expectedFrames} frames`
      );
    }
  }

  /** True once a Complete frame, sent or synthesized, was emitted. */
  get completed(): boolean {
    return this.complete;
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
    } else {
      this.emitSkeletonOnce();
    }
    if (type === FrameType.Complete) {
      this.complete = true;
      this.emitCounted({ ...(frame as CompleteFrame), total_frames: this.emitted + 1 });
      return;
    }
    this.emitCounted(frame as Frame); // a Skeleton or Patch frame; PJSClient validates the rest
  }

  /** Emits the Skeleton and Complete frames the server did not send; throws like {@link requireWhole}. */
  finish(): void {
    this.requireWhole();
    this.emitSkeletonOnce();
    if (this.complete) return;
    this.complete = true;
    this.emitCounted({
      frame_type: FrameType.Complete,
      priority: Priority.Critical,
      stream_id: this.streamId,
      total_frames: this.emitted + 1
    });
  }

  private emitSkeletonOnce(): void {
    if (this.skeleton) return;
    this.skeleton = true;
    this.emitCounted({
      frame_type: FrameType.Skeleton,
      priority: Priority.Critical,
      payload: {},
      complete: false,
      stream_id: this.streamId
    });
  }

  private emitCounted(frame: Frame): void {
    this.emitted++;
    this.emit(frame);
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

  async disconnect(): Promise<void> {
    this.endActive(new PJSError(PJSErrorType.ConnectionError, 'Client disconnected'));
    this.isConnected = false;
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

  /** Hands a parsed frame to `ledger`; a Complete frame that arrives early fails the stream. */
  protected acceptFrame(ledger: FrameLedger, frame: unknown): void {
    if (frameTypeOf(frame) === FrameType.Complete) {
      ledger.requireWhole(1);
    }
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
    const ledger = new FrameLedger(target.streamId, target.expectedFrames, (frame) => this.emitFrame(frame));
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
    this.ensureOk(response);
    await this.processStreamingResponse(response, ledger, signal);
  }

  /** Creates and starts the stream, then asks the server to generate its frames. */
  private async prepareStream(data: JsonValue, options: StreamOptions, signal: AbortSignal): Promise<StreamTarget> {
    const headers = { ...this.config.headers, ...options.headers };
    const streams = `${this.config.baseUrl}/pjs/sessions/${encodeURIComponent(options.sessionId)}/streams`;

    const created = await this.requestJson(streams, { data }, headers, signal);
    const streamId = field(created, 'stream_id');
    if (typeof streamId !== 'string') {
      throw new PJSError(PJSErrorType.ProtocolError, 'Stream response has no stream_id');
    }

    const stream = `${streams}/${encodeURIComponent(streamId)}`;
    await this.requestJson(`${stream}/start`, undefined, headers, signal);
    const generated = await this.requestJson(
      `${stream}/generate-frames`,
      { priority_threshold: this.config.priorityThreshold, max_frames: MAX_FRAMES },
      headers,
      signal
    );

    const url = new URL(`${stream}/frames/stream`);
    url.searchParams.set('priority', String(this.config.priorityThreshold));
    Object.entries(options.queryParams ?? {}).forEach(([key, value]) => url.searchParams.set(key, value));
    const frameCount = field(generated, 'frame_count');
    return { streamId, url, expectedFrames: typeof frameCount === 'number' ? frameCount : undefined };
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
    this.ensureOk(response);
    return response.json() as Promise<unknown>;
  }

  private ensureOk(response: Response): void {
    if (!response.ok) {
      throw new PJSError(PJSErrorType.ConnectionError, `HTTP ${response.status}: ${response.statusText}`);
    }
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
