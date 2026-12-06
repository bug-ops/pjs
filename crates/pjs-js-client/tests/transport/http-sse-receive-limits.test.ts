/**
 * @jest-environment node
 *
 * Acceptance tests for #780: the HTTP and SSE transports enforce the same
 * receiver limits as the WebSocket transport: cumulative `maxStreamBytes`
 * (the NDJSON line buffer is bounded by it) and the patch path depth cap,
 * which `JsonReconstructor` applies to every transport.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { JsonReconstructor } from '../../src/core/json-reconstructor.js';
import { HttpTransport } from '../../src/transport/http.js';
import { StreamByteBudget, utf8ByteLength } from '../../src/transport/limits.js';
import { SSETransport } from '../../src/transport/sse.js';
import {
  type Frame,
  MAX_PATCH_PATH_DEPTH,
  type PatchFrame,
  PJSError,
  PJSErrorType,
  TransportType
} from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  PATCH_FRAME,
  SESSION_ID,
  SKELETON_FRAME,
  makeConfig
} from '../helpers/fake-pjs-server.js';

const flush = (): Promise<void> => new Promise((resolve) => setImmediate(resolve));

describe('StreamByteBudget', () => {
  test('stays within the limit up to and including it', () => {
    const budget = new StreamByteBudget(10);

    expect(budget.consume(6)).toBe(true);
    expect(budget.consume(4)).toBe(true);
    expect(budget.consume(1)).toBe(false);
  });

  test('utf8ByteLength matches TextEncoder', () => {
    for (const text of ['abc', 'ж', '€', '😀', '\ud800x']) {
      expect(utf8ByteLength(text)).toBe(new TextEncoder().encode(text).length);
    }
  });
});

describe('JsonReconstructor patch path depth', () => {
  function patchAt(depth: number): PatchFrame {
    return {
      frame_type: 'Patch',
      priority: 75,
      stream_id: 's',
      payload: { patches: [{ path: `$${'.a'.repeat(depth)}`, value: 1, operation: 'set' }] }
    } as unknown as PatchFrame;
  }

  function initialized(): JsonReconstructor {
    const reconstructor = new JsonReconstructor();
    reconstructor.processSkeleton({ frame_type: 'Skeleton', payload: {} } as never);
    return reconstructor;
  }

  test('a path of MAX_PATCH_PATH_DEPTH segments is applied', () => {
    const result = initialized().applyPatch(patchAt(MAX_PATCH_PATH_DEPTH));

    expect(result.appliedPatches).toBe(1);
  });

  test('a longer path is skipped and builds no state', () => {
    const reconstructor = initialized();

    const result = reconstructor.applyPatch(patchAt(MAX_PATCH_PATH_DEPTH + 1));

    expect(result.skippedPatches).toBe(1);
    expect(reconstructor.getCurrentState()).toEqual({});
  });

  test('a 200000-segment path leaves the state readable', () => {
    const reconstructor = initialized();

    reconstructor.applyPatch(patchAt(200_000));

    expect(reconstructor.getCurrentState()).toEqual({});
  });
});

describe('HttpTransport receiver limits', () => {
  let server: FakePjsServer;
  let bodyChunks: Uint8Array[] = [];
  let cancelled = false;
  let pulled = 0;

  beforeEach(() => {
    cancelled = false;
    pulled = 0;
    server = new FakePjsServer([]);
    server.install();
    const delegate = globalThis.fetch;
    globalThis.fetch = (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
      const url = input instanceof Request ? input.url : String(input);
      if ((init?.method ?? 'GET') === 'GET' && new URL(url).pathname.endsWith('/frames/stream')) {
        const chunks = bodyChunks;
        let index = 0;
        const body = new ReadableStream<Uint8Array>({
          pull(controller) {
            pulled++;
            if (index < chunks.length) {
              controller.enqueue(chunks[index++]);
            } else {
              controller.close();
            }
          },
          cancel() {
            cancelled = true;
          }
        });
        return Promise.resolve(new Response(body, { status: 200 }));
      }
      return delegate(input, init);
    };
  });

  afterEach(() => server.restore());

  const encode = (text: string): Uint8Array => new TextEncoder().encode(text);
  const ndjson = (...frames: unknown[]): Uint8Array => encode(frames.map((f) => `${JSON.stringify(f)}\n`).join(''));

  async function run(maxStreamBytes?: number): Promise<{ frames: Frame[]; outcome: unknown }> {
    const config = { ...makeConfig(TransportType.HTTP), ...(maxStreamBytes === undefined ? {} : { maxStreamBytes }) };
    const transport = new HttpTransport(config);
    await transport.connect();
    const frames: Frame[] = [];
    transport.on('frame', (frame: Frame) => frames.push(frame));
    transport.on('error', () => undefined);
    const outcome = await transport
      .startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT })
      .then(() => 'ok' as const, (error: unknown) => error);
    return { frames, outcome };
  }

  test('a body within the cap streams normally', async () => {
    bodyChunks = [ndjson(SKELETON_FRAME, PATCH_FRAME, COMPLETE_FRAME)];

    const { frames, outcome } = await run();

    expect(outcome).toBe('ok');
    expect(frames.map((frame) => frame.frame_type)).toEqual(['Skeleton', 'Patch', 'Complete']);
  });

  test('a body past maxStreamBytes fails with a ProtocolError and cancels the reader', async () => {
    const first = ndjson(SKELETON_FRAME);
    bodyChunks = [first, ndjson(PATCH_FRAME), ndjson(COMPLETE_FRAME)];

    const { frames, outcome } = await run(first.byteLength + 10);

    expect(outcome).toBeInstanceOf(PJSError);
    expect((outcome as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect(frames.map((frame) => frame.frame_type)).toEqual(['Skeleton']);
    expect(cancelled).toBe(true);
    expect(pulled).toBeLessThan(4);
  });

  test('a long body without a newline is cut off at the cap', async () => {
    const chunk = encode('x'.repeat(1024));
    bodyChunks = Array.from({ length: 64 }, () => chunk);

    const { outcome } = await run(8 * 1024);

    expect((outcome as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect(cancelled).toBe(true);
  });

  test('lines and multibyte characters split across chunks are reassembled', async () => {
    const patch = { ...PATCH_FRAME, payload: { patches: [{ path: '$.name', value: 'жж', operation: 'set' }] } };
    const bytes = ndjson(SKELETON_FRAME, patch, COMPLETE_FRAME);
    bodyChunks = Array.from({ length: Math.ceil(bytes.length / 7) }, (_, i) => bytes.slice(i * 7, i * 7 + 7));

    const { frames, outcome } = await run();

    expect(outcome).toBe('ok');
    expect(frames.map((frame) => frame.frame_type)).toEqual(['Skeleton', 'Patch', 'Complete']);
    expect((frames[1] as PatchFrame).payload.patches[0].value).toBe('жж');
  });

  test('a deep patch path over HTTP is skipped and the final state stays readable', async () => {
    const deep = { ...PATCH_FRAME, payload: { patches: [{ path: `$${'.a'.repeat(5000)}`, value: 1, operation: 'set' }] } };
    bodyChunks = [ndjson(SKELETON_FRAME, deep, COMPLETE_FRAME)];
    const client = new PJSClient({ baseUrl: 'http://localhost:3000', transport: TransportType.HTTP, timeout: 2000 });
    await client.connect();

    const result = await client.stream('/x', { data: DOCUMENT });

    expect(result).toEqual(SKELETON_FRAME.payload);
  });
});

describe('SSETransport receiver limits', () => {
  class FakeEventSource {
    static latest: FakeEventSource | undefined;
    onopen: ((event: unknown) => void) | null = null;
    onmessage: ((event: { data: string }) => void) | null = null;
    onerror: ((event: unknown) => void) | null = null;
    closed = false;

    constructor(readonly url: string) {
      FakeEventSource.latest = this;
    }

    addEventListener(): void {}

    close(): void {
      this.closed = true;
    }
  }

  const original = Object.getOwnPropertyDescriptor(globalThis, 'EventSource');
  let server: FakePjsServer;

  beforeEach(() => {
    Object.defineProperty(globalThis, 'EventSource', { value: FakeEventSource, configurable: true, writable: true });
    server = new FakePjsServer([]);
    server.install();
  });

  afterEach(() => {
    server.restore();
    if (original) {
      Object.defineProperty(globalThis, 'EventSource', original);
    } else {
      Reflect.deleteProperty(globalThis, 'EventSource');
    }
  });

  async function started(maxStreamBytes: number) {
    const transport = new SSETransport({ ...makeConfig(TransportType.ServerSentEvents), maxStreamBytes });
    await transport.connect();
    const frames: Frame[] = [];
    transport.on('frame', (frame: Frame) => frames.push(frame));
    transport.on('error', () => undefined);
    const outcome = transport
      .startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT })
      .then(() => 'ok' as const, (error: unknown) => error);
    await flush();
    await flush();
    return { frames, outcome, source: FakeEventSource.latest as FakeEventSource };
  }

  test('events past maxStreamBytes fail the stream with a ProtocolError and close the source', async () => {
    const skeleton = JSON.stringify(SKELETON_FRAME);
    const { frames, outcome, source } = await started(utf8ByteLength(skeleton) + 10);

    source.onmessage?.({ data: skeleton });
    source.onmessage?.({ data: JSON.stringify(PATCH_FRAME) });
    source.onmessage?.({ data: JSON.stringify(COMPLETE_FRAME) });

    const error = await outcome;
    expect(error).toBeInstanceOf(PJSError);
    expect((error as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect(frames.map((frame) => frame.frame_type)).toEqual(['Skeleton']);
    expect(source.closed).toBe(true);
  });
});
