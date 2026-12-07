/**
 * @jest-environment node
 *
 * Acceptance tests for the SSE `error` event (#817 extra): a server-sent
 * `event: error` is charged against `maxStreamBytes` before it is parsed, and
 * it does not complete the stream. A body that ends or fails before the
 * Complete frame rejects.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { SSETransport } from '../../src/transport/sse.js';
import { utf8ByteLength } from '../../src/transport/limits.js';
import { PJSError, PJSErrorType, TransportType } from '../../src/types/index.js';
import { flush, frameEvent, installFakeEventStreams, type FakeEventStream, type FakeEventStreams } from '../helpers/fake-event-stream.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  SESSION_ID,
  SKELETON_FRAME,
  makeConfig
} from '../helpers/fake-pjs-server.js';

let server: FakePjsServer;
let fake: FakeEventStreams;

beforeEach(() => {
  server = new FakePjsServer([]);
  server.install();
  fake = installFakeEventStreams();
});

afterEach(() => {
  fake.restore();
  server.restore();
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
  const source = fake.streams[0] as FakeEventStream;
  return { outcome, errors, source };
}

async function settledOrPending(outcome: Promise<unknown>): Promise<unknown> {
  return Promise.race([outcome, flush().then(() => 'pending' as const)]);
}

describe('a server-sent error event', () => {
  test('is charged against maxStreamBytes and fails the stream when it overflows', async () => {
    const { outcome, errors, source } = await started(utf8ByteLength(frameEvent(SKELETON_FRAME)) + 10);
    source.deliver(SKELETON_FRAME);

    source.named('error', JSON.stringify({ message: 'x'.repeat(100) }));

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

    source.named('error', JSON.stringify({ message: 'backend failed' }));

    await flush();
    expect(await settledOrPending(outcome)).toBe('pending');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(PJSError);
    expect(errors[0]?.message).toBe('backend failed');
    expect(source.closed).toBe(false);

    source.deliver(COMPLETE_FRAME);
    expect(await outcome).toBe('ok');
  });
});

describe('the end of the response', () => {
  test('a clean end of the body before the Complete frame rejects with a ConnectionError', async () => {
    const { outcome, source } = await started();
    source.deliver(SKELETON_FRAME);

    source.end();

    expect(((await outcome) as PJSError).type).toBe(PJSErrorType.ConnectionError);
  });

  test('a failed read rejects the stream with a ConnectionError', async () => {
    const { outcome, source } = await started();
    source.deliver(SKELETON_FRAME);

    source.fail();

    expect(((await outcome) as PJSError).type).toBe(PJSErrorType.ConnectionError);
  });
});
