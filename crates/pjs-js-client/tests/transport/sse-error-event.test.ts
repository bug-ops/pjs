/**
 * @jest-environment node
 *
 * Acceptance tests for the SSE `error` event (#817 extra): a server-sent
 * `event: error` is charged against `maxStreamBytes` before it is parsed, and
 * it no longer completes the stream (the `onerror` handler used to treat it as
 * a clean end of page). A connection error without data still ends the page.
 *
 * The EventSource double mirrors the HTML event-handler order: every `error`
 * dispatch reaches the `onerror` handler property first and the
 * `addEventListener('error')` listeners after it.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { SSETransport } from '../../src/transport/sse.js';
import { utf8ByteLength } from '../../src/transport/limits.js';
import { PJSError, PJSErrorType, TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  SESSION_ID,
  SKELETON_FRAME,
  makeConfig
} from '../helpers/fake-pjs-server.js';

class OrderedEventSource extends EventTarget {
  static latest: OrderedEventSource | undefined;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  closed = false;

  constructor(readonly url: string) {
    super();
    OrderedEventSource.latest = this;
  }

  close(): void {
    this.closed = true;
  }

  open(): void {
    this.onopen?.(new Event('open'));
  }

  deliver(frame: unknown): void {
    this.onmessage?.(new MessageEvent('message', { data: JSON.stringify(frame) }));
  }

  /** Dispatches an `error` event: the handler property first, then the listeners. */
  dispatchError(event: Event): void {
    this.onerror?.(event);
    this.dispatchEvent(event);
  }

  serverError(data: string): void {
    this.dispatchError(new MessageEvent('error', { data }));
  }

  connectionError(): void {
    this.dispatchError(new Event('error'));
  }
}

const flush = (): Promise<void> => new Promise((resolve) => setImmediate(resolve));
const originalEventSource = Object.getOwnPropertyDescriptor(globalThis, 'EventSource');
let server: FakePjsServer;

beforeEach(() => {
  OrderedEventSource.latest = undefined;
  Object.defineProperty(globalThis, 'EventSource', {
    value: OrderedEventSource,
    configurable: true,
    writable: true
  });
  server = new FakePjsServer([]);
  server.install();
});

afterEach(() => {
  server.restore();
  if (originalEventSource) {
    Object.defineProperty(globalThis, 'EventSource', originalEventSource);
  } else {
    Reflect.deleteProperty(globalThis, 'EventSource');
  }
});

async function started(maxStreamBytes?: number) {
  const config = {
    ...makeConfig(TransportType.ServerSentEvents),
    ...(maxStreamBytes === undefined ? {} : { maxStreamBytes })
  };
  const transport = new SSETransport(config);
  await transport.connect();
  const errors: Error[] = [];
  transport.on('error', (error: Error) => errors.push(error));
  const outcome = transport
    .startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT })
    .then(() => 'ok' as const, (error: unknown) => error);
  await flush();
  await flush();
  const source = OrderedEventSource.latest as OrderedEventSource;
  source.open();
  return { outcome, errors, source };
}

async function settledOrPending(outcome: Promise<unknown>): Promise<unknown> {
  return Promise.race([outcome, flush().then(() => 'pending' as const)]);
}

describe('a server-sent error event', () => {
  test('is charged against maxStreamBytes and fails the stream when it overflows', async () => {
    const skeleton = JSON.stringify(SKELETON_FRAME);
    const { outcome, errors, source } = await started(utf8ByteLength(skeleton) + 10);
    source.deliver(SKELETON_FRAME);

    source.serverError(JSON.stringify({ message: 'x'.repeat(100) }));

    const error = await outcome;
    expect(error).toBeInstanceOf(PJSError);
    expect((error as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect((error as PJSError).message).toContain('maxStreamBytes');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(PJSError);
    expect((errors[0] as PJSError).type).toBe(PJSErrorType.ProtocolError);
    expect(errors[0]?.message).toContain('maxStreamBytes');
    expect(errors.some((emitted) => emitted.message.includes('x'.repeat(100)))).toBe(false);
    expect(source.closed).toBe(true);
  });

  test('is emitted as an error and does not complete the stream', async () => {
    const { outcome, errors, source } = await started();
    source.deliver(SKELETON_FRAME);

    source.serverError(JSON.stringify({ message: 'backend failed' }));

    expect(await settledOrPending(outcome)).toBe('pending');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(PJSError);
    expect(errors[0]?.message).toBe('backend failed');
    expect(source.closed).toBe(false);

    source.deliver(COMPLETE_FRAME);
    expect(await outcome).toBe('ok');
  });
});

describe('a connection error after a clean open', () => {
  test('still ends the page and resolves the stream', async () => {
    const { outcome, errors, source } = await started();
    source.deliver(SKELETON_FRAME);

    source.connectionError();

    expect(await outcome).toBe('ok');
    expect(errors).toEqual([]);
    expect(source.closed).toBe(true);
  });
});
