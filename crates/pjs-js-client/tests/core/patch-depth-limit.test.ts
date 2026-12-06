/**
 * @jest-environment node
 *
 * Acceptance tests for #817 (patch value depth): a patch is invalid when
 * `path.length + containerDepth(value) > MAX_PATCH_PATH_DEPTH` (128), mirroring
 * the server's `PriorityStreamer::check_depth`. The WebSocket transport fails
 * the stream with a ProtocolError; `JsonReconstructor` skips the patch and
 * refuses an over-deep skeleton, so the recursive `deepClone` stays bounded and
 * no `RangeError` escapes.
 *
 * Assumed API: `exceedsPatchDepth(pathLength: number, value: unknown): boolean`
 * exported from `src/core/json-path.ts`.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { exceedsPatchDepth } from '../../src/core/json-path.js';
import { JsonReconstructor } from '../../src/core/json-reconstructor.js';
import { WebSocketTransport } from '../../src/transport/websocket.js';
import {
  type Frame,
  MAX_PATCH_PATH_DEPTH,
  type PatchFrame,
  PJSError,
  PJSErrorType,
  type SkeletonFrame
} from '../../src/types/index.js';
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

/** `depth` nested arrays around a leaf, built iteratively so the test itself cannot overflow. */
function nested(depth: number): unknown {
  let value: unknown = 1;
  for (let i = 0; i < depth; i++) value = [value];
  return value;
}

const HUGE = 200_000;

describe('exceedsPatchDepth', () => {
  test('counts the path plus the containers of the value against the limit', () => {
    expect(exceedsPatchDepth(100, nested(28))).toBe(false);
    expect(exceedsPatchDepth(100, nested(29))).toBe(true);
  });

  test('a scalar adds no depth', () => {
    expect(exceedsPatchDepth(MAX_PATCH_PATH_DEPTH, 1)).toBe(false);
    expect(exceedsPatchDepth(MAX_PATCH_PATH_DEPTH, 'text')).toBe(false);
    expect(exceedsPatchDepth(MAX_PATCH_PATH_DEPTH, null)).toBe(false);
  });

  test('objects count like arrays', () => {
    let value: unknown = 1;
    for (let i = 0; i < 29; i++) value = { k: value };

    expect(exceedsPatchDepth(100, value)).toBe(true);
  });

  test('a value nested 200000 deep is measured without a RangeError', () => {
    expect(exceedsPatchDepth(0, nested(HUGE))).toBe(true);
  });
});

describe('JsonReconstructor', () => {
  const pathAt = (segments: number): string => `$${'.a'.repeat(segments)}`;

  function patchFrame(segments: number, value: unknown): PatchFrame {
    return {
      frame_type: 'Patch',
      priority: 75,
      stream_id: 's',
      payload: { patches: [{ path: pathAt(segments), value, operation: 'set' }] }
    } as unknown as PatchFrame;
  }

  function initialized(): JsonReconstructor {
    const reconstructor = new JsonReconstructor();
    reconstructor.processSkeleton({ frame_type: 'Skeleton', payload: {} } as unknown as SkeletonFrame);
    return reconstructor;
  }

  test('applies a patch whose path plus value depth reaches the limit', () => {
    const result = initialized().applyPatch(patchFrame(100, nested(28)));

    expect(result.appliedPatches).toBe(1);
  });

  test('skips a patch one container past the limit and builds no state', () => {
    const reconstructor = initialized();

    const result = reconstructor.applyPatch(patchFrame(100, nested(29)));

    expect(result.skippedPatches).toBe(1);
    expect(reconstructor.getCurrentState()).toEqual({});
  });

  test('skips a patch whose value is nested 200000 deep without throwing', () => {
    const reconstructor = initialized();

    const result = reconstructor.applyPatch(patchFrame(1, nested(HUGE)));

    expect(result.skippedPatches).toBe(1);
    expect(reconstructor.getCurrentState()).toEqual({});
  });

  test.each([
    ['at the limit', MAX_PATCH_PATH_DEPTH, true],
    ['one past the limit', MAX_PATCH_PATH_DEPTH + 1, false],
    ['200000 deep', HUGE, false]
  ])('a skeleton %s', (_label, depth, accepted) => {
    const reconstructor = new JsonReconstructor();

    const result = reconstructor.processSkeleton({
      frame_type: 'Skeleton',
      payload: nested(depth)
    } as unknown as SkeletonFrame);

    expect(result.success).toBe(accepted);
  });
});

describe('WebSocketTransport', () => {
  beforeEach(() => installFakes(UUID_1, UUID_2));
  afterEach(() => restoreFakes());

  async function connected() {
    const transport = new WebSocketTransport(makeConfig());
    const connecting = transport.connect();
    const socket = FakeSocket.latest();
    socket.open();
    await connecting;
    const frames: Frame[] = [];
    transport.on('frame', (frame: Frame) => frames.push(frame));
    const outcome = settle(transport.startStream('/x', { sessionId: 's', streamId: 'st', data: { a: 1 } }));
    await flush();
    return { socket, outcome, frames };
  }

  async function expectProtocolError(outcome: ReturnType<typeof settle>, socket: FakeSocket, frames: Frame[]) {
    const settled = await settledOrPending(outcome);
    expect(settled).not.toBe('pending');
    const error = (settled as { error: unknown }).error as PJSError;
    expect(error).toBeInstanceOf(PJSError);
    expect(error.type).toBe(PJSErrorType.ProtocolError);
    expect(frames).toEqual([]);
    expect(socket.sentMessages().map((message) => message.type)).toEqual(['StreamInit', 'StreamCancel']);
  }

  const path = (segments: number): string[] => Array.from({ length: segments }, () => 'a');

  test('accepts a patch whose path plus value depth reaches the limit', async () => {
    const { socket, outcome, frames } = await connected();

    socket.receive(patchMessage(0, [['set', path(100), nested(28)]], UUID_1));
    socket.receive(completeMessage(UUID_1));

    expect(await outcome).toEqual({ ok: true });
    expect(frames.some((frame) => frame.frame_type === 'Patch')).toBe(true);
  });

  test('fails the stream with a ProtocolError one container past the limit', async () => {
    const { socket, outcome, frames } = await connected();

    socket.receive(patchMessage(0, [['set', path(100), nested(29)]], UUID_1));

    await expectProtocolError(outcome, socket, frames);
  });

  test('fails the stream with a ProtocolError for a value nested 200000 deep, with no RangeError', async () => {
    const { socket, outcome, frames } = await connected();
    const value = `${'['.repeat(HUGE)}1${']'.repeat(HUGE)}`;
    const raw =
      `{"type":"StreamPatch","data":{"session_id":"${UUID_1}","frame_id":0,"priority":80,` +
      `"patches":[["set",["a"],${value}]],"is_complete":false}}`;

    expect(() => socket.receive(raw)).not.toThrow();

    await expectProtocolError(outcome, socket, frames);
  });
});
