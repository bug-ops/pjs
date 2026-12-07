/**
 * @jest-environment node
 *
 * Acceptance tests for #644: SSETransport must deliver the named `shutdown`
 * event as a typed transport 'shutdown' notification, stop reading the
 * event stream and never reconnect.
 */

import { describe, test, expect, beforeEach, afterEach } from '@jest/globals';
import { SSETransport } from '../../src/transport/sse.js';
import { PJSError, TransportType } from '../../src/types/index.js';
import { flush, installFakeEventStreams, type FakeEventStream, type FakeEventStreams } from '../helpers/fake-event-stream.js';
import { FakePjsServer, SESSION_ID, makeConfig } from '../helpers/fake-pjs-server.js';

describe('SSETransport shutdown event', () => {
  let fake: FakeEventStreams;
  let transport: SSETransport;
  let source: FakeEventStream;
  let shutdowns: number;
  let errors: Error[];
  let frames: unknown[];
  let started: Promise<unknown>;
  let server: FakePjsServer;

  beforeEach(async () => {
    server = new FakePjsServer([]);
    server.install();
    fake = installFakeEventStreams();

    transport = new SSETransport(makeConfig(TransportType.ServerSentEvents));
    shutdowns = 0;
    errors = [];
    frames = [];
    transport.on('shutdown', () => { shutdowns += 1; });
    transport.on('error', (error: Error) => { errors.push(error); });
    transport.on('frame', (frame: unknown) => { frames.push(frame); });

    await transport.connect();
    started = transport
      .startStream('/s1', { sessionId: SESSION_ID, streamId: 'stream-1', data: { a: 1 } })
      .catch(() => undefined);
    await flush();
    source = fake.streams[0]!;
  });

  afterEach(async () => {
    await transport.disconnect();
    await started;
    fake.restore();
    server.restore();
  });

  const shutdown = async (): Promise<void> => {
    source.named('shutdown', '{"event":"shutdown"}');
    await flush();
  };

  test('emits shutdown once when the server sends the named event', async () => {
    await shutdown();

    expect(shutdowns).toBe(1);
  });

  test('emits no error and no frame for the shutdown event', async () => {
    await shutdown();

    expect(errors).toEqual([]);
    expect(frames).toEqual([]);
  });

  test('cancels the body so nothing more is read', async () => {
    await shutdown();

    expect(source.closed).toBe(true);
  });

  test('emits shutdown exactly once when the event is repeated', async () => {
    source.write('event: shutdown\ndata: {"event":"shutdown"}\n\n'.repeat(2));
    await flush();

    expect(shutdowns).toBe(1);
  });

  test('keeps reporting plain connection errors before any shutdown', async () => {
    source.fail();
    await started;

    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(PJSError);
    expect(shutdowns).toBe(0);
  });

  test('still delivers regular frames before the shutdown event', async () => {
    const frame = { frame_type: 'Skeleton', priority: 100, payload: {} };
    source.deliver(frame);
    await shutdown();

    expect(frames).toEqual([frame]);
    expect(shutdowns).toBe(1);
  });
});
