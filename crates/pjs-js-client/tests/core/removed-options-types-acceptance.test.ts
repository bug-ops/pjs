/**
 * Type-level acceptance test for #872: the options nothing reads are not part of
 * the public types. Enforced by `npm run typecheck`: jest transpiles without type checks.
 */

import { describe, expect, test } from '@jest/globals';
import type { PJSClientConfig, StreamOptions } from '../../src/types/index.js';

type Absent<T, K extends string> = K extends keyof T ? false : true;

describe('removed options (#872)', () => {
  test('priorityStrategy, bufferSize and maxConcurrentStreams are not declared', () => {
    const priorityStrategy: Absent<StreamOptions, 'priorityStrategy'> = true;
    const bufferSize: Absent<PJSClientConfig, 'bufferSize'> = true;
    const maxConcurrentStreams: Absent<PJSClientConfig, 'maxConcurrentStreams'> = true;

    expect([priorityStrategy, bufferSize, maxConcurrentStreams]).toEqual([true, true, true]);
  });
});
