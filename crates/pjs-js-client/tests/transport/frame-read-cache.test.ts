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
import { DOCUMENT, FakePjsServer, SESSION_ID, makeConfig } from '../helpers/fake-pjs-server.js';

let server: FakePjsServer;

afterEach(() => server.restore());

describe.each([
  ['HTTP', HttpTransport, TransportType.HTTP],
  ['SSE', SSETransport, TransportType.ServerSentEvents]
] as const)('%s frame read', (_name, Transport, type) => {
  test('uses cache: no-store and sends no cache-control header', async () => {
    server = new FakePjsServer([]);
    server.install();
    const serve = globalThis.fetch;
    let read: RequestInit | undefined;
    globalThis.fetch = (input, init) => {
      if (init?.method === 'GET') read = init;
      return serve(input, init);
    };
    const transport = new Transport(makeConfig(type));
    await transport.connect();

    await transport.startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT });

    expect(read?.cache).toBe('no-store');
    expect(new Headers(read?.headers).has('cache-control')).toBe(false);
  });
});
