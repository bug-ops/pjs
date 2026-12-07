/**
 * @jest-environment node
 *
 * #872: a root below `priorityThreshold` resolves like over HTTP, `null` for an
 * array or scalar root and `{}` for an object root.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { Priority, TransportType, type JsonValue } from '../../src/types/index.js';
import {
  completeMessage,
  FakeSocket,
  flush,
  installFakes,
  patchMessage,
  restoreFakes,
  UUID_1
} from '../helpers/fake-websocket.js';

beforeEach(() => installFakes(UUID_1));
afterEach(() => restoreFakes());

describe('withheld WebSocket root (#872)', () => {
  test.each<[string, JsonValue, unknown[][], JsonValue]>([
    ['array', [1], [['set', [], [1]]], null],
    ['split array', [1], [['set', [], []], ['append', [], [1]]], null],
    ['scalar', 42, [['set', [], 42]], null],
    ['object', { a: 1 }, [['merge', [], { a: 1 }]], {}]
  ])('%s root', async (_kind, data, patches, expected) => {
    const client = new PJSClient({
      baseUrl: 'http://localhost:3000',
      transport: TransportType.WebSocket,
      priorityThreshold: Priority.Critical
    });
    const connected = client.connect();
    await flush();
    FakeSocket.latest().open();
    await connected;

    const result = client.stream('/ignored', { data });
    await flush();
    const socket = FakeSocket.latest();
    patches.forEach((patch, i) => socket.receive(patchMessage(i, [patch], UUID_1, Priority.High)));
    socket.receive(completeMessage(UUID_1));

    await expect(result).resolves.toEqual(expected);
    await client.disconnect();
  });
});
