/**
 * Acceptance tests for #925: a patch counted in `skippedPatches` leaves the
 * state unchanged; only an applied `set` creates parent objects.
 */

import { describe, test, expect } from '@jest/globals';
import { JsonReconstructor } from '../../src/core/json-reconstructor.js';
import { formatJsonPath, type JsonPathSegment } from '../../src/core/json-path.js';
import {
  FrameType,
  PATCH_OPERATIONS,
  Priority,
  type PatchFrame,
  type PatchOperation,
  type SkeletonFrame
} from '../../src/types/index.js';

function run(start: unknown, patch: PatchOperation) {
  const reconstructor = new JsonReconstructor();
  reconstructor.processSkeleton({
    frame_type: FrameType.Skeleton,
    priority: Priority.Critical,
    payload: start
  } as SkeletonFrame);
  const result = reconstructor.applyPatch({
    frame_type: FrameType.Patch,
    priority: Priority.High,
    payload: { patches: [patch] }
  } as PatchFrame);
  return { result, state: reconstructor.getCurrentState() as unknown };
}

describe('JsonReconstructor skipped patches change nothing', () => {
  test.each<PatchOperation>([
    { operation: 'append', path: '$.a.b', value: [1] },
    { operation: 'merge', path: '$.a.b', value: { m: 1 } },
    { operation: 'append_str', path: '$.a.b', value: 'x' },
    { operation: 'delete', path: '$.a.b', value: undefined },
    { operation: 'set', path: '$.a.b[0]', value: 1 },
    { operation: 'set', path: '$.a.b.c[0]', value: 1 }
  ])('skips $operation at $path on an empty object', (patch) => {
    const { result, state } = run({}, patch);

    expect(result).toMatchObject({ appliedPatches: 0, skippedPatches: 1 });
    expect(state).toEqual({});
  });

  test('holds for every generated single-patch case', () => {
    const starts: unknown[] = [
      {},
      [],
      's',
      null,
      { a: 1 },
      { a: null },
      { a: 's' },
      { a: [] },
      { a: [{}] },
      { a: {} },
      { a: { b: 1 } },
      { a: { b: [] } }
    ];
    const segments: JsonPathSegment[] = [
      { kind: 'key', key: 'a' },
      { kind: 'key', key: 'b' },
      { kind: 'index', index: 0 },
      { kind: 'index', index: 1 }
    ];
    const paths: JsonPathSegment[][] = [[]];
    for (let length = 1, previous = paths.slice(); length <= 3; length++) {
      previous = previous.flatMap((prefix) => segments.map((segment) => [...prefix, segment]));
      paths.push(...previous);
    }
    const values: unknown[] = [1, 'x', [2], { m: 1 }];

    let skippedCases = 0;
    const changed: string[] = [];
    for (const start of starts) {
      for (const operation of PATCH_OPERATIONS) {
        for (const segmentList of paths) {
          for (const value of values) {
            const patch = { operation, path: formatJsonPath(segmentList), value };
            const { result, state } = run(start, patch);
            if (result.skippedPatches === 0) continue;
            skippedCases++;
            if (JSON.stringify(state) !== JSON.stringify(start)) {
              changed.push(`${JSON.stringify(start)} ${JSON.stringify(patch)}`);
            }
          }
        }
      }
    }

    expect(skippedCases).toBeGreaterThan(1000);
    expect(changed).toEqual([]);
  });
});
