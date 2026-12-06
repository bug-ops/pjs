/**
 * @jest-environment node
 *
 * #861 client side: `disconnect()` closes the HTTP session, and a stream that
 * fails or is dropped before its frames exist is cancelled on the server.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { HttpTransport } from '../../src/transport/http.js';
import { TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  SESSION_ID,
  SKELETON_FRAME,
  STREAM_ID,
  makeConfig
} from '../helpers/fake-pjs-server.js';

const SESSION = `/pjs/sessions/${SESSION_ID}`;
const CANCEL = `${SESSION}/streams/${STREAM_ID}/cancel`;
const OPTIONS = { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT };

let server: FakePjsServer;
let transport: HttpTransport;

beforeEach(async () => {
  server = new FakePjsServer([SKELETON_FRAME, COMPLETE_FRAME]);
  server.install();
  transport = new HttpTransport(makeConfig(TransportType.HTTP));
  transport.on('error', () => {});
  await transport.connect();
});

afterEach(() => server.restore());

describe('server-side release', () => {
  test('disconnect closes the session once', async () => {
    await transport.disconnect();
    await transport.disconnect();

    expect(server.requestsTo('POST', `${SESSION}/close`)).toHaveLength(1);
  });

  test('a completed stream is not cancelled', async () => {
    await transport.startStream('/x', OPTIONS);

    expect(server.requestsTo('POST', CANCEL)).toHaveLength(0);
  });

  test('a stream whose generation fails is cancelled', async () => {
    const serve = globalThis.fetch;
    globalThis.fetch = (input, init) =>
      String(input).endsWith('/generate-frames')
        ? Promise.resolve(new Response('{}', { status: 500 }))
        : serve(input, init);

    await expect(transport.startStream('/x', OPTIONS)).rejects.toThrow('HTTP 500');

    expect(server.requestsTo('POST', CANCEL)).toHaveLength(1);
  });

  test('a stream stopped while it is being created is cancelled', async () => {
    const stopped = transport.startStream('/x', OPTIONS).catch(() => undefined);

    await transport.stopStream();
    await stopped;
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(server.requestsTo('POST', CANCEL)).toHaveLength(1);
    expect(server.requestsTo('POST', '/start')).toHaveLength(0);
  });
});
