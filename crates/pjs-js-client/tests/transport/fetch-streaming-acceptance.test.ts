/**
 * @jest-environment node
 *
 * Acceptance tests for #833 (SSE is read with `fetch`: no `EventSource`, headers
 * and abort signal on every request, bounded parsing) and #874 (a truncated or
 * unparsable frame response rejects over HTTP and SSE).
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { PJSError, PJSErrorType, PJSEvent, TransportType, type PJSClientConfig } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  PATCH_FRAME,
  SESSION_ID,
  SKELETON_FRAME,
  STREAM_ID
} from '../helpers/fake-pjs-server.js';

const TOKEN = 'Bearer acceptance-token';
const FRAMES = [SKELETON_FRAME, PATCH_FRAME, COMPLETE_FRAME];

interface Script {
  /** Text chunks of the `frames/stream` body, delivered one read at a time. */
  readonly chunks: readonly string[];
  readonly frameCount?: number;
  /** Keep the body open after the last chunk. */
  readonly stall?: boolean;
}

interface Seen {
  readonly method: string;
  readonly path: string;
  readonly headers: Headers;
  readonly signal: AbortSignal | undefined;
}

const originalFetch = globalThis.fetch;
const originalEventSource = Object.getOwnPropertyDescriptor(globalThis, 'EventSource');
let seen: Seen[];
let bodyCancelled: boolean;

beforeEach(() => {
  seen = [];
  bodyCancelled = false;
  // Node 22 and 24 expose no EventSource; drop the one the jest setup installs.
  Reflect.deleteProperty(globalThis, 'EventSource');
});

afterEach(() => {
  globalThis.fetch = originalFetch;
  if (originalEventSource) Object.defineProperty(globalThis, 'EventSource', originalEventSource);
});

/** Serves the shipped routes behind an auth check. */
function serve(script: Script): void {
  globalThis.fetch = (input: unknown, init?: RequestInit): Promise<Response> => {
    const url = new URL(String(input instanceof URL ? input.href : input));
    const headers = new Headers(init?.headers);
    const method = (init?.method ?? 'GET').toUpperCase();
    seen.push({ method, path: url.pathname, headers, signal: init?.signal ?? undefined });
    if (headers.get('authorization') !== TOKEN) {
      return Promise.resolve(new Response('{}', { status: 401 }));
    }
    if (method === 'GET') {
      const pending = [...script.chunks];
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          init?.signal?.addEventListener('abort', () => controller.error(new DOMException('aborted', 'AbortError')));
        },
        pull(controller) {
          const chunk = pending.shift();
          if (chunk !== undefined) {
            controller.enqueue(new TextEncoder().encode(chunk));
          } else if (!script.stall) {
            controller.close();
          }
        },
        cancel() {
          bodyCancelled = true;
        }
      });
      return Promise.resolve(new Response(body, { status: 200 }));
    }
    const reply = url.pathname === '/pjs/sessions'
      ? { session_id: SESSION_ID }
      : { stream_id: STREAM_ID, frame_count: script.frameCount };
    return Promise.resolve(new Response(JSON.stringify(reply), { status: 200 }));
  };
}

const sse = (frame: unknown): string => `data: ${JSON.stringify(frame)}\n\n`;
const ndjson = (frame: unknown): string => `${JSON.stringify(frame)}\n`;

function makeClient(transport: TransportType, config: Partial<PJSClientConfig> = {}): PJSClient {
  return new PJSClient({
    baseUrl: 'http://localhost:3000',
    transport,
    headers: { Authorization: TOKEN },
    timeout: 2000,
    ...config
  });
}

const frameRead = (): Seen | undefined => seen.find((r) => r.method === 'GET' && r.path.endsWith('/frames/stream'));

const outcome = (promise: Promise<unknown>): Promise<unknown> =>
  promise.then(
    (value) => ({ resolved: value }),
    (error: unknown) => error
  );

async function until(condition: () => boolean): Promise<void> {
  for (let i = 0; i < 100 && !condition(); i++) {
    await new Promise((resolve) => setImmediate(resolve));
  }
}

describe('SSE over fetch (#833)', () => {
  const streamSse = (client = makeClient(TransportType.ServerSentEvents)): Promise<unknown> =>
    client.stream('/ignored', { data: DOCUMENT });

  test('streams from an auth-protected server without EventSource', async () => {
    serve({ chunks: FRAMES.map(sse), frameCount: 3 });

    await expect(streamSse()).resolves.toEqual(DOCUMENT);
    expect(frameRead()?.headers.get('accept')).toBe('text/event-stream');
    expect(seen.map((r) => r.headers.get('authorization'))).toEqual(seen.map(() => TOKEN));
    expect(seen.every((r) => r.signal !== undefined)).toBe(true);
  });

  test('sends per-stream headers on the frame read', async () => {
    serve({ chunks: FRAMES.map(sse), frameCount: 3 });
    const client = makeClient(TransportType.ServerSentEvents);

    await client.stream('/ignored', { data: DOCUMENT, headers: { 'X-Trace': 'abc' } });

    expect(frameRead()?.headers.get('x-trace')).toBe('abc');
  });

  test('parses CRLF line ends, comments, named frame events and events split across chunks', async () => {
    const events = FRAMES.map((frame) => `event: frame\r\ndata: ${JSON.stringify(frame)}\r\n\r\n`).join('');
    const chunks = `: keep-alive\r\n\r\n${events}`.match(/[\s\S]{1,7}/g) ?? [];
    serve({ chunks, frameCount: 3 });

    await expect(streamSse()).resolves.toEqual(DOCUMENT);
  });

  test('rejects an endless line that exceeds maxStreamBytes and cancels the body', async () => {
    serve({ chunks: [`data: ${'x'.repeat(4096)}`], frameCount: 3, stall: true });

    const error = await outcome(streamSse(makeClient(TransportType.ServerSentEvents, { maxStreamBytes: 1024 })));

    expect((error as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect((error as PJSError).message).toContain('maxStreamBytes');
    expect(bodyCancelled || frameRead()?.signal?.aborted).toBe(true);
  });

  test('disconnect aborts the frame read', async () => {
    serve({ chunks: [sse(SKELETON_FRAME)], frameCount: 3, stall: true });
    const client = makeClient(TransportType.ServerSentEvents);
    await client.connect();
    const stream = outcome(streamSse(client));
    await until(() => frameRead() !== undefined);

    await client.disconnect();

    expect(frameRead()?.signal?.aborted).toBe(true);
    expect(await stream).toBeInstanceOf(PJSError);
  });

  test('reports a server shutdown event', async () => {
    serve({ chunks: ['event: shutdown\ndata: {"event":"shutdown"}\n\n'], frameCount: 3, stall: true });
    const client = makeClient(TransportType.ServerSentEvents);
    let shutdowns = 0;
    client.on(PJSEvent.ServerShutdown, () => {
      shutdowns += 1;
    });

    const error = await outcome(streamSse(client));

    expect((error as PJSError).type).toBe(PJSErrorType.ServerShutdown);
    expect(shutdowns).toBe(1);
  });
});

describe.each([
  ['HTTP', TransportType.HTTP, ndjson, '{oops\n'],
  ['SSE', TransportType.ServerSentEvents, sse, 'data: {oops\n\n']
] as const)('truncated stream over %s (#874)', (_name, transport, encode, broken) => {
  const run = (): Promise<unknown> => outcome(makeClient(transport).stream('/ignored', { data: DOCUMENT }));

  test('rejects when fewer frames than frame_count arrive', async () => {
    serve({ chunks: [encode(PATCH_FRAME)], frameCount: 5 });

    const error = await run();

    expect(frameRead()).toBeDefined();
    expect((error as PJSError).type).toBe(PJSErrorType.ConnectionError);
  });

  test('rejects on an unparsable frame even when every counted frame arrives', async () => {
    serve({ chunks: [encode(SKELETON_FRAME), broken, encode(PATCH_FRAME), encode(COMPLETE_FRAME)], frameCount: 3 });

    const error = await run();

    expect(frameRead()).toBeDefined();
    expect((error as PJSError).type).toBe(PJSErrorType.ConnectionError);
  });
});
