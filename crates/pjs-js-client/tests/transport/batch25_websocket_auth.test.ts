/**
 * @jest-environment node
 *
 * Acceptance tests for #827 and #835 (JS side): the `pjs.v1` subprotocol,
 * single-use tickets from `webSocketTicket`, and headers that cannot be sent.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { WebSocketTransport } from '../../src/transport/websocket.js';
import { type PJSClientConfig, PJSErrorType } from '../../src/types/index.js';
import {
  FakeSocket,
  UUID_1,
  flush,
  installFakes,
  makeConfig,
  restoreFakes,
  settle,
  settledOrPending,
  type Outcome
} from '../helpers/fake-websocket.js';

let offered: unknown[] = [];

class ProtocolSocket extends FakeSocket {
  protocol = 'pjs.v1';

  constructor(url: string, protocols?: string[]) {
    super(url);
    offered.push(protocols);
  }
}

beforeEach(() => {
  installFakes(UUID_1);
  offered = [];
  Object.defineProperty(globalThis, 'WebSocket', { value: ProtocolSocket, configurable: true, writable: true });
});
afterEach(() => restoreFakes());

type Ticketed = Required<PJSClientConfig> & { webSocketTicket?: () => Promise<string> };

function transportWith(extra: Partial<Ticketed>): WebSocketTransport {
  return new WebSocketTransport({ ...makeConfig(), ...extra } as Required<PJSClientConfig>);
}

/** Connects, opening the created socket (if any) with the given selected protocol. */
async function connect(transport: WebSocketTransport, protocol = 'pjs.v1'): Promise<Outcome> {
  const before = FakeSocket.instances.length;
  const outcome = settle(transport.connect());
  await flush();
  if (FakeSocket.instances.length > before) {
    const socket = FakeSocket.latest() as ProtocolSocket;
    socket.protocol = protocol;
    socket.open();
  }
  return outcome;
}

const configurationError = { ok: false, error: { type: PJSErrorType.ConfigurationError } };

describe('WebSocket upgrade authentication', () => {
  test('offers pjs.v1 and a fresh ticket on every connect', async () => {
    let issued = 0;
    const transport = transportWith({ webSocketTicket: async () => `ticket${++issued}` });

    await connect(transport);
    await connect(transport);

    expect(offered).toEqual([
      ['pjs.v1', 'pjs.ticket.ticket1'],
      ['pjs.v1', 'pjs.ticket.ticket2']
    ]);
  });

  test('rejects connect when the server does not select pjs.v1', async () => {
    const outcome = await connect(transportWith({}), '');

    expect(offered).toEqual([['pjs.v1']]);
    expect(outcome.ok).toBe(false);
  });

  test.each<[string, () => Promise<string>]>([
    ['a rejecting provider', () => Promise.reject(new Error('no ticket'))],
    ['a value unsafe as a subprotocol', () => Promise.resolve('a b,c')]
  ])('opens no socket for %s', async (_, webSocketTicket) => {
    const outcome = await connect(transportWith({ webSocketTicket }));

    expect(FakeSocket.instances).toHaveLength(0);
    expect(outcome.ok).toBe(false);
  });

  test('configured headers fail connect instead of being dropped', async () => {
    const outcome = await connect(transportWith({ headers: { Authorization: 'Bearer x' } }));

    expect(outcome).toMatchObject(configurationError);
  });

  test('per-stream headers fail the stream instead of being dropped', async () => {
    const transport = transportWith({});
    await connect(transport);
    const options = { sessionId: 's', streamId: 'st', data: { a: 1 }, headers: { Authorization: 'Bearer x' } };

    const outcome = settle(transport.startStream('/x', options));

    expect(await settledOrPending(outcome)).toMatchObject(configurationError);
  });
});
