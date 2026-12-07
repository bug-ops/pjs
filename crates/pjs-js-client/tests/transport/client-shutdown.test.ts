/**
 * @jest-environment node
 *
 * Acceptance tests for #644 at the PJSClient level: a transport 'shutdown'
 * becomes PJSEvent.ServerShutdown followed by Disconnected{reason}, and the
 * client is no longer connected.
 */

import { describe, test, expect, beforeEach, afterEach } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { PJSEvent, TransportType } from '../../src/types/index.js';
import { flush, installFakeEventStreams, type FakeEventStreams } from '../helpers/fake-event-stream.js';
import { FakePjsServer } from '../helpers/fake-pjs-server.js';

describe('PJSClient server shutdown', () => {
  let server: FakePjsServer;
  let fake: FakeEventStreams;
  let client: PJSClient;
  let order: string[];
  let reasons: Array<string | undefined>;

  beforeEach(async () => {
    server = new FakePjsServer([]);
    server.install();
    fake = installFakeEventStreams();
    client = new PJSClient({
      baseUrl: 'http://localhost:3000',
      transport: TransportType.ServerSentEvents,
      timeout: 100
    });
    order = [];
    reasons = [];
    client.on(PJSEvent.ServerShutdown, () => { order.push('shutdown'); });
    client.on(PJSEvent.Disconnected, ({ reason }) => {
      order.push('disconnected');
      reasons.push(reason);
    });

    const streaming = client.stream('/s1', { data: {} }).catch(() => undefined);
    await flush();
    fake.streams[0]!.named('shutdown', '{"event":"shutdown"}');
    await streaming;
  });

  afterEach(() => {
    fake.restore();
    server.restore();
  });

  test('emits ServerShutdown then Disconnected', () => {
    expect(order).toEqual(['shutdown', 'disconnected']);
  });

  test('reports the server shutdown as the disconnect reason', () => {
    expect(reasons).toEqual(['server shutdown']);
  });

  test('marks the client as disconnected', () => {
    expect(client.isClientConnected()).toBe(false);
  });
});
