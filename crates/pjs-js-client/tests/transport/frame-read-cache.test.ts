/**
 * @jest-environment node
 *
 * The frame read bypasses the HTTP cache without a `Cache-Control` request
 * header, which the server's CORS allow list does not include.
 */

import { afterEach, describe, expect, test } from '@jest/globals';
import { HttpTransport } from '../../src/transport/http.js';
import { SSETransport } from '../../src/transport/sse.js';
import { TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  SESSION_ID,
  SKELETON_FRAME,
  makeConfig
} from '../helpers/fake-pjs-server.js';

let server: FakePjsServer;

afterEach(() => server.restore());

describe.each([
  ['HTTP', HttpTransport, TransportType.HTTP],
  ['SSE', SSETransport, TransportType.ServerSentEvents]
] as const)('%s frame read', (_name, Transport, type) => {
  test('uses cache: no-store and sends no cache-control header', async () => {
    server = new FakePjsServer([SKELETON_FRAME, COMPLETE_FRAME]);
    server.install();
    const serve = globalThis.fetch;
    let read: RequestInit | undefined;
    globalThis.fetch = (input, init) => {
      if (init?.method !== 'GET') return serve(input, init);
      read = init;
      const events = [SKELETON_FRAME, COMPLETE_FRAME].map((frame) => `data: ${JSON.stringify(frame)}\n\n`);
      const lines = [SKELETON_FRAME, COMPLETE_FRAME].map((frame) => `${JSON.stringify(frame)}\n`);
      return Promise.resolve(new Response((type === TransportType.HTTP ? lines : events).join('')));
    };
    const transport = new Transport(makeConfig(type));
    await transport.connect();

    await transport.startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT });

    expect(read?.cache).toBe('no-store');
    expect(new Headers(read?.headers).has('cache-control')).toBe(false);
  });
});
