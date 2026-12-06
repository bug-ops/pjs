/**
 * @jest-environment node
 *
 * Acceptance tests for #785: a `frame` listener that throws on the Complete
 * frame must not escape the WebSocket `onmessage` handler. The stream still
 * resolves and the failure is reported once, as an `error` event carrying a
 * StreamError "Frame listener threw" with the listener's exception attached.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { WebSocketTransport } from '../../src/transport/websocket.js';
import { type Frame, FrameType, PJSError, PJSErrorType } from '../../src/types/index.js';
import {
  FakeSocket,
  UUID_1,
  UUID_2,
  completeMessage,
  flush,
  installFakes,
  makeConfig,
  restoreFakes,
  settle,
  settledOrPending
} from '../helpers/fake-websocket.js';

beforeEach(() => installFakes(UUID_1, UUID_2));
afterEach(() => restoreFakes());

const BOOM = new Error('boom');

async function connected() {
  const transport = new WebSocketTransport(makeConfig());
  const connecting = transport.connect();
  const socket = FakeSocket.latest();
  socket.open();
  await connecting;
  const errors: Error[] = [];
  transport.on('error', (error: Error) => errors.push(error));
  transport.on('frame', (frame: Frame) => {
    if (frame.frame_type === FrameType.Complete) throw BOOM;
  });
  const outcome = settle(transport.startStream('/x', { sessionId: 's', streamId: 'st', data: { a: 1 } }));
  await flush();
  return { socket, outcome, errors };
}

describe('a frame listener that throws on the Complete frame', () => {
  test('does not escape onmessage', async () => {
    const { socket } = await connected();

    expect(() => socket.receive(completeMessage(UUID_1))).not.toThrow();
  });

  test('still resolves the stream', async () => {
    const { socket, outcome } = await connected();

    socket.receive(completeMessage(UUID_1));

    expect(await settledOrPending(outcome)).toEqual({ ok: true });
  });

  test('reports the failure once as a StreamError carrying the listener exception', async () => {
    const { socket, outcome, errors } = await connected();

    socket.receive(completeMessage(UUID_1));
    await outcome;

    expect(errors).toHaveLength(1);
    const [error] = errors as [PJSError];
    expect(error).toBeInstanceOf(PJSError);
    expect(error.type).toBe(PJSErrorType.StreamError);
    expect(error.message).toBe('Frame listener threw');
    expect(error.originalError).toBe(BOOM);
  });

  test('sends no StreamCancel: the completed stream needs none', async () => {
    const { socket, outcome } = await connected();

    socket.receive(completeMessage(UUID_1));
    await outcome;

    expect(socket.sentMessages().map((message) => message.type)).toEqual(['StreamInit']);
  });
});
