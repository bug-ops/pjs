/**
 * @jest-environment node
 *
 * While `disconnect()` waits for the session close, the client is already
 * disconnected and later calls wait for it.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { PJSEvent, TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  PATCH_FRAME,
  SKELETON_FRAME
} from '../helpers/fake-pjs-server.js';

let server: FakePjsServer;
let client: PJSClient;
let answerClose: () => void;
let disconnects: number;

const flush = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  server = new FakePjsServer([SKELETON_FRAME, PATCH_FRAME, COMPLETE_FRAME]);
  server.install();
  const serve = globalThis.fetch;
  globalThis.fetch = (input, init) =>
    String(input).endsWith('/close')
      ? new Promise((resolve) => {
        answerClose = () => resolve(new Response(null, { status: 204 }));
      })
      : serve(input, init);
  client = new PJSClient({ baseUrl: 'http://localhost:3000', transport: TransportType.HTTP });
  disconnects = 0;
  client.on(PJSEvent.Disconnected, () => {
    disconnects += 1;
  });
  await client.connect();
});

afterEach(() => server.restore());

describe('pending disconnect()', () => {
  test('reports disconnected at once and is shared by a second call', async () => {
    const first = client.disconnect();
    const second = client.disconnect();

    expect(client.isClientConnected()).toBe(false);
    expect(client.getSessionId()).toBeUndefined();
    expect(second).toBe(first);

    answerClose();
    await second;
    expect(disconnects).toBe(1);
  });

  test('stream() waits for it, then runs on a new session', async () => {
    const closing = client.disconnect();
    const streaming = client.stream('/x', { data: DOCUMENT });
    await flush();
    expect(server.requestsTo('POST', '/pjs/sessions')).toHaveLength(1);

    answerClose();
    await closing;

    await expect(streaming).resolves.toEqual(DOCUMENT);
    expect(server.requestsTo('POST', '/pjs/sessions')).toHaveLength(2);
  });
});
