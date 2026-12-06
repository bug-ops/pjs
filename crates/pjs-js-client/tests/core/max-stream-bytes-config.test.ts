/**
 * @jest-environment node
 *
 * Acceptance tests for #781 (config half): `maxStreamBytes` must be a positive
 * safe integer. `NaN`, `Infinity`, zero, negatives and fractions used to
 * disable or invert the cap silently; they now fail at construction with a
 * `ConfigurationError`, both through `PJSClient` and through a transport built
 * directly from a config.
 *
 * Assumed API: `parseMaxStreamBytes(value: number): number` exported from
 * `src/transport/limits.ts`.
 */

import { describe, expect, test } from '@jest/globals';
import { PJSClient } from '../../src/core/client.js';
import { HttpTransport } from '../../src/transport/http.js';
import { parseMaxStreamBytes } from '../../src/transport/limits.js';
import { WebSocketTransport } from '../../src/transport/websocket.js';
import { PJSError, PJSErrorType, TransportType } from '../../src/types/index.js';
import { makeConfig } from '../helpers/fake-websocket.js';

const INVALID: ReadonlyArray<[string, number]> = [
  ['NaN', Number.NaN],
  ['Infinity', Number.POSITIVE_INFINITY],
  ['-Infinity', Number.NEGATIVE_INFINITY],
  ['zero', 0],
  ['a negative number', -1],
  ['a fraction', 1.5],
  ['an integer beyond the safe range', 2 ** 53]
];

function configurationErrorOf(build: () => unknown): PJSError {
  try {
    build();
  } catch (error) {
    expect(error).toBeInstanceOf(PJSError);
    expect((error as PJSError).type).toBe(PJSErrorType.ConfigurationError);
    return error as PJSError;
  }
  throw new Error('expected a ConfigurationError, but construction succeeded');
}

describe('parseMaxStreamBytes', () => {
  test.each([1, 16 * 1024 * 1024, Number.MAX_SAFE_INTEGER])('returns %d unchanged', (value) => {
    expect(parseMaxStreamBytes(value)).toBe(value);
  });

  test.each(INVALID)('rejects %s with a ConfigurationError', (_label, value) => {
    configurationErrorOf(() => parseMaxStreamBytes(value));
  });
});

describe('PJSClient maxStreamBytes', () => {
  test.each(INVALID)('rejects %s at construction', (_label, value) => {
    configurationErrorOf(() => new PJSClient({ baseUrl: 'http://localhost:3000', maxStreamBytes: value }));
  });

  test('accepts a positive safe integer and keeps the default when unset', () => {
    expect(() => new PJSClient({ baseUrl: 'http://localhost:3000', maxStreamBytes: 1024 })).not.toThrow();
    expect(() => new PJSClient({ baseUrl: 'http://localhost:3000' })).not.toThrow();
  });
});

describe('transports built from a config', () => {
  test.each(INVALID)('WebSocketTransport rejects %s', (_label, value) => {
    configurationErrorOf(() => new WebSocketTransport({ ...makeConfig(), maxStreamBytes: value }));
  });

  test.each(INVALID)('HttpTransport rejects %s', (_label, value) => {
    configurationErrorOf(
      () => new HttpTransport({ ...makeConfig(), transport: TransportType.HTTP, maxStreamBytes: value })
    );
  });
});
