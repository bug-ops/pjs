/**
 * @jest-environment node
 *
 * Acceptance tests for #781 (transport half): a WebSocket message longer than
 * the whole `maxStreamBytes` limit is rejected before `JSON.parse` runs, with
 * or without an active stream. The check compares against the whole limit, not
 * the remaining budget, so a stream that ends just under the cap still
 * completes (its small `StreamComplete` message is not charged).
 */

import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { WebSocketTransport } from '../../src/transport/websocket.js';
import { type Frame, PJSError, PJSErrorType } from '../../src/types/index.js';
import {
  FakeSocket,
  UUID_1,
  UUID_2,
  completeMessage,
  flush,
  installFakes,
  makeConfig,
  patchMessage,
  restoreFakes,
  settle,
  settledOrPending
} from '../helpers/fake-websocket.js';

beforeEach(() => installFakes(UUID_1, UUID_2));
afterEach(() => {
  jest.restoreAllMocks();
  restoreFakes();
});

const CAP = 16 * 1024;

async function connected(maxStreamBytes: number) {
  const transport = new WebSocketTransport({ ...makeConfig(), maxStreamBytes });
  const connecting = transport.connect();
  const socket = FakeSocket.latest();
  socket.open();
  await connecting;
  const frames: Frame[] = [];
  const errors: Error[] = [];
  transport.on('frame', (frame: Frame) => frames.push(frame));
  transport.on('error', (error: Error) => errors.push(error));
  return { transport, socket, frames, errors };
}

function begin(transport: WebSocketTransport) {
  return settle(transport.startStream('/x', { sessionId: 's', streamId: 'st', data: { a: 1 } }));
}

const oversizedRaw = (sessionId: string): string =>
  JSON.stringify(patchMessage(0, [['set', ['a'], 'x'.repeat(200_000)]], sessionId));

describe('a message longer than the whole limit', () => {
  test('fails the active stream with a ProtocolError without parsing the message', async () => {
    const { transport, socket, frames } = await connected(CAP);
    const outcome = begin(transport);
    await flush();
    const raw = oversizedRaw(UUID_1);
    const parse = jest.spyOn(JSON, 'parse');

    socket.receive(raw);

    const settled = await settledOrPending(outcome);
    expect(settled).not.toBe('pending');
    const error = (settled as { error: unknown }).error as PJSError;
    expect(error).toBeInstanceOf(PJSError);
    expect(error.type).toBe(PJSErrorType.ProtocolError);
    expect(parse).not.toHaveBeenCalledWith(raw);
    expect(frames).toEqual([]);
    expect(socket.sentMessages().map((message) => message.type)).toEqual(['StreamInit', 'StreamCancel']);
  });

  test('is dropped without parsing and without an error when no stream is active', async () => {
    const { socket, errors } = await connected(CAP);
    const raw = oversizedRaw(UUID_1);
    const parse = jest.spyOn(JSON, 'parse');

    expect(() => socket.receive(raw)).not.toThrow();

    expect(parse).not.toHaveBeenCalledWith(raw);
    expect(errors).toEqual([]);
  });
});

describe('a stream that ends just under the cap', () => {
  /** A `StreamPatch` message of exactly `target` UTF-8 bytes. */
  function patchOfLength(target: number): string {
    const base = Buffer.byteLength(JSON.stringify(patchMessage(0, [['set', ['a'], '']], UUID_1)));
    const raw = JSON.stringify(patchMessage(0, [['set', ['a'], 'x'.repeat(target - base)]], UUID_1));
    expect(Buffer.byteLength(raw)).toBe(target);
    return raw;
  }

  test('still completes: the StreamComplete message is not held against the remaining budget', async () => {
    const complete = JSON.stringify(completeMessage(UUID_1));
    expect(Buffer.byteLength(complete)).toBeGreaterThan(10);
    const patch = patchOfLength(1000);
    const { transport, socket } = await connected(1010);
    const outcome = begin(transport);
    await flush();

    socket.receive(patch);
    socket.receive(complete);

    expect(await settledOrPending(outcome)).toEqual({ ok: true });
  });

  test('a single message of exactly the limit is accepted', async () => {
    const patch = patchOfLength(1000);
    const { transport, socket } = await connected(1000);
    const outcome = begin(transport);
    await flush();

    socket.receive(patch);
    socket.receive(completeMessage(UUID_1));

    expect(await settledOrPending(outcome)).toEqual({ ok: true });
  });
});
