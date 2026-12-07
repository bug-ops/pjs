/**
 * @jest-environment node
 *
 * #874: a response that starts correctly but holds fewer frames than the
 * `frame_count` of generate-frames is rejected, with or without a Complete frame.
 */

import { afterEach, describe, expect, test } from '@jest/globals';
import { HttpTransport } from '../../src/transport/http.js';
import { SSETransport } from '../../src/transport/sse.js';
import { PJSErrorType, TransportType } from '../../src/types/index.js';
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

afterEach(() => server.restore());

describe.each([
  ['HTTP', HttpTransport, TransportType.HTTP, (frame: unknown) => `${JSON.stringify(frame)}\n`],
  ['SSE', SSETransport, TransportType.ServerSentEvents, (frame: unknown) => `data: ${JSON.stringify(frame)}\n\n`]
] as const)('%s frame count', (_name, Transport, type, encode) => {
  test.each([
    ['an early Complete frame', [SKELETON_FRAME, COMPLETE_FRAME]],
    ['a body that ends without Complete', [SKELETON_FRAME, PATCH_FRAME]]
  ])('rejects %s', async (_case, frames) => {
    server = new FakePjsServer([]);
    server.install();
    const serve = globalThis.fetch;
    globalThis.fetch = (input, init) => {
      if (init?.method === 'GET') return Promise.resolve(new Response(frames.map(encode).join('')));
      if (String(input).endsWith('/generate-frames')) {
        return Promise.resolve(new Response(JSON.stringify({ frame_count: 5 })));
      }
      return serve(input, init);
    };
    const transport = new Transport(makeConfig(type));
    transport.on('error', () => {});
    await transport.connect();

    await expect(
      transport.startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT })
    ).rejects.toMatchObject({
      type: PJSErrorType.ConnectionError,
      message: 'Stream truncated: received 2 of 5 frames'
    });
  });
});
