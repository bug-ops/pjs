/**
 * @jest-environment node
 *
 * Acceptance test for #873: statistics of finished streams are a FIFO of at most 100.
 */

import { afterEach, beforeEach, describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { TransportType } from '../../src/types/index.js';
import {
  COMPLETE_FRAME,
  DOCUMENT,
  FakePjsServer,
  PATCH_FRAME,
  SKELETON_FRAME
} from '../helpers/fake-pjs-server.js';

let server: FakePjsServer;

beforeEach(() => {
  server = new FakePjsServer([SKELETON_FRAME, PATCH_FRAME, COMPLETE_FRAME]);
  server.install();
});

afterEach(() => {
  server.restore();
});

describe('PJSClient stream statistics (#873)', () => {
  test('after 130 streams only the latest 100 are kept', async () => {
    const client = new PJSClient({ baseUrl: 'http://localhost:3000', transport: TransportType.HTTP });
    await client.connect();
    const ids: string[] = [];

    for (let i = 0; i < 130; i++) {
      await client.stream('/data', { data: DOCUMENT });
      const stats = client.getStreamStats();
      ids.push(stats[stats.length - 1].streamId);
    }

    expect(client.getStreamStats().map((stats) => stats.streamId)).toEqual(ids.slice(-100));
    await client.disconnect();
  });
});
