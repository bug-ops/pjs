/**
 * @jest-environment node
 *
 * Acceptance tests for #872: the WebSocket transport honours `priorityThreshold`,
 * and the options nothing reads are gone from `DEFAULT_CONFIG`.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { DEFAULT_CONFIG } from '../../src/index.js';
import { Priority, TransportType } from '../../src/types/index.js';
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

describe('WebSocket priorityThreshold (#872)', () => {
  test('drops patch frames below the threshold and keeps those at it', async () => {
    const client = new PJSClient({
      baseUrl: 'http://localhost:3000',
      transport: TransportType.WebSocket,
      priorityThreshold: Priority.Critical
    });
    const connected = client.connect();
    await flush();
    FakeSocket.latest().open();
    await connected;

    const result = client.stream('/ignored', { data: { debug: 1, id: 2 } });
    await flush();
    const socket = FakeSocket.latest();
    socket.receive(patchMessage(0, [['set', ['debug'], 1]], UUID_1, 99));
    socket.receive(patchMessage(1, [['set', ['id'], 2]], UUID_1, 100));
    socket.receive(completeMessage(UUID_1));

    await expect(result).resolves.toEqual({ id: 2 });
    await client.disconnect();
  });
});

describe('DEFAULT_CONFIG (#872)', () => {
  test.each(['bufferSize', 'maxConcurrentStreams'])('has no %s', (option) => {
    expect(Object.keys(DEFAULT_CONFIG)).not.toContain(option);
  });
});
