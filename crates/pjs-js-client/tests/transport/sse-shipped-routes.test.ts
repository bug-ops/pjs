/**
 * @jest-environment node
 *
 * Acceptance tests for #735 (track H1): SSETransport creates the session and
 * the stream through the shipped REST routes, then reads `frames/stream` as
 * `text/event-stream`. It emits each `data:` frame, sets `total_frames` on the
 * Complete frame, and rejects a superseded stream with STREAM_ERROR.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { SSETransport } from '../../src/transport/sse.js';
import { type Frame, PJSError, PJSErrorType, TransportType } from '../../src/types/index.js';
import { flush, installFakeEventStreams, type FakeEventStreams } from '../helpers/fake-event-stream.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  PATCH_FRAME,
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

async function startedTransport(): Promise<{ transport: SSETransport; started: Promise<unknown> }> {
  const transport = new SSETransport(makeConfig(TransportType.ServerSentEvents));
  await transport.connect();
  const started = transport
    .startStream('/ignored', { sessionId: SESSION_ID, streamId: 'client-side-id', data: DOCUMENT })
    .then(
      () => undefined,
      (error: unknown) => error
    );
  await flush();
  return { transport, started };
}

describe('SSETransport over the shipped routes', () => {
  test('connect creates a session with a string client_info', async () => {
    const transport = new SSETransport(makeConfig(TransportType.ServerSentEvents));

    const connected = await transport.connect();

    const [request] = server.requestsTo('POST', '/pjs/sessions');
    expect(typeof (request.body as { client_info: unknown }).client_info).toBe('string');
    expect(connected.sessionId).toBe(SESSION_ID);
  });

  test('startStream creates the stream with the document and reads frames/stream', async () => {
    await startedTransport();

    const [created] = server.requestsTo('POST', `/pjs/sessions/${SESSION_ID}/streams`);
    expect(created.body).toEqual({ data: DOCUMENT });
    expect(fake.streams).toHaveLength(1);
    expect(new URL(fake.streams[0]!.url).pathname).toBe(new URL(server.streamUrl()).pathname);
    expect(server.requests.filter((r) => r.path.startsWith('/pjs/stream/'))).toEqual([]);
  });

  test('every data: frame is emitted and the Complete frame carries total_frames', async () => {
    const { transport } = await startedTransport();
    const frames: Frame[] = [];
    transport.on('frame', (frame: Frame) => frames.push(frame));
    const source = fake.streams[0]!;

    source.deliver(SKELETON_FRAME);
    source.deliver(PATCH_FRAME);
    source.deliver(COMPLETE_FRAME);
    await flush();

    expect(frames.map((frame) => frame.frame_type)).toEqual(['Skeleton', 'Patch', 'Complete']);
    expect((frames[2] as { total_frames?: number }).total_frames).toBe(3);
  });

  test('a second startStream rejects the first with STREAM_ERROR and closes its response', async () => {
    const { transport, started } = await startedTransport();

    const second = transport
      .startStream('/b', { sessionId: SESSION_ID, streamId: 'b', data: { b: 2 } })
      .then(
        () => undefined,
        (error: unknown) => error
      );
    await flush();

    const error = await Promise.race([started, flush().then(() => 'still pending')]);
    expect(error).toBeInstanceOf(PJSError);
    expect((error as PJSError).type).toBe(PJSErrorType.StreamError);
    expect(fake.streams[0]!.closed).toBe(true);
    await transport.disconnect();
    await second;
  });
});
