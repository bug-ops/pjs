/**
 * @jest-environment node
 *
 * #1013: a failed HTTP response keeps the server's error text and
 * `Retry-After`, and an input refusal is not reported as a connection error.
 */

import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { HttpTransport } from '../../src/transport/http.js';
import { SSETransport } from '../../src/transport/sse.js';
import { PJSErrorType, TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  makeConfig,
  SESSION_ID,
  SKELETON_FRAME
} from '../helpers/fake-pjs-server.js';

const serve = globalThis.fetch;
let transport: HttpTransport;

function respond(response: Response): void {
  globalThis.fetch = () => Promise.resolve(response);
}

beforeEach(() => {
  transport = new HttpTransport(makeConfig(TransportType.HTTP));
});

afterEach(() => {
  globalThis.fetch = serve;
});

/** A 503 whose headers arrive but whose body never ends. */
function stalledRefusal(): Response {
  return new Response(new ReadableStream(), {
    status: 503,
    statusText: 'Service Unavailable',
    headers: { 'Retry-After': '60' }
  });
}

const STALLED_FAILURE = {
  type: PJSErrorType.ConnectionError,
  message: 'HTTP 503: Service Unavailable',
  context: { status: 503, retryAfter: '60' }
};

describe('failed HTTP responses', () => {
  test.each([
    [400, PJSErrorType.ValidationError],
    [413, PJSErrorType.ValidationError],
    [422, PJSErrorType.ValidationError],
    [401, PJSErrorType.ConnectionError],
    [500, PJSErrorType.ConnectionError]
  ])('%d is a %s with the server text', async (status, type) => {
    respond(new Response('{"error":"too large"}', { status, statusText: 'Refused' }));

    await expect(transport.connect()).rejects.toMatchObject({
      type,
      message: `HTTP ${status}: Refused - too large`,
      context: { status, serverError: 'too large' }
    });
  });

  test('keeps Retry-After', async () => {
    respond(new Response('{"error":"at capacity"}', { status: 503, headers: { 'Retry-After': '60' } }));

    await expect(transport.connect()).rejects.toMatchObject({
      type: PJSErrorType.ConnectionError,
      context: { status: 503, serverError: 'at capacity', retryAfter: '60' }
    });
  });

  test.each([
    ['a non-JSON body', '<html>bad gateway</html>'],
    ['a body without an error string', '{"error":{"code":1}}'],
    ['an empty body', ''],
    ['an oversized body', JSON.stringify({ error: 'x'.repeat(100_000) })]
  ])('reports the status alone for %s', async (_name, body) => {
    respond(new Response(body, { status: 502, statusText: 'Bad Gateway' }));

    await expect(transport.connect()).rejects.toMatchObject({
      message: 'HTTP 502: Bad Gateway',
      context: { status: 502 }
    });
  });

  test.each([
    ['HTTP', HttpTransport, TransportType.HTTP],
    ['SSE', SSETransport, TransportType.ServerSentEvents]
  ] as const)('%s frame read settles when the error body never ends', async (_name, Transport, type) => {
    const server = new FakePjsServer([SKELETON_FRAME, COMPLETE_FRAME]);
    server.install();
    const fake = globalThis.fetch;
    globalThis.fetch = (input, init) =>
      String(input).includes('/frames/stream') ? Promise.resolve(stalledRefusal()) : fake(input, init);
    const stalled = new Transport({ ...makeConfig(type), timeout: 100 });
    stalled.on('error', () => {});
    await stalled.connect();

    const stream = stalled.startStream('/x', { sessionId: SESSION_ID, streamId: 'c', data: DOCUMENT });

    await expect(stream).rejects.toMatchObject(STALLED_FAILURE);
    server.restore();
  });

  test('gives up on an error body after 1 s even with a longer request timeout', async () => {
    jest.useFakeTimers();
    respond(stalledRefusal());
    const patient = new HttpTransport({ ...makeConfig(TransportType.HTTP), timeout: 30_000 });
    const failed = expect(patient.connect()).rejects.toMatchObject(STALLED_FAILURE);

    await jest.advanceTimersByTimeAsync(1000);

    await failed;
    jest.useRealTimers();
  });

  test('keeps control characters out of the message, not out of the context', async () => {
    const error = 'line\r\nforged\u001b[31m';
    respond(new Response(JSON.stringify({ error }), { status: 400, statusText: 'Bad Request' }));

    await expect(transport.connect()).rejects.toMatchObject({
      message: 'HTTP 400: Bad Request - line forged [31m',
      context: { serverError: error }
    });
  });
});
