/**
 * Shared patch cases for #925, run here through `JsonReconstructor` and in
 * `crates/pjs-core/tests/patch_conformance_acceptance.rs` through the Rust one.
 * A case either expects one result of both appliers, or names one of the
 * accepted differences of spec 073 and states the result of each side.
 */

import { describe, test, expect } from '@jest/globals';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { JsonReconstructor } from '../../src/core/json-reconstructor.js';
import {
  FrameType,
  Priority,
  type PatchFrame,
  type PatchOperationKind,
  type SkeletonFrame
} from '../../src/types/index.js';

/** The depth limit of spec 073 has no case; `patch-depth-limit.test.ts` covers this side. */
const DIFFERENCES = ['failing-patch', 'set-creates-parents', 'scalar-append', 'delete'] as const;

interface Result {
  readonly state: unknown;
  readonly skipped: number;
}

type Case = {
  readonly name: string;
  readonly start: unknown;
  readonly patches: ReadonlyArray<{ op: PatchOperationKind; path: string; value?: unknown }>;
} & (
  | { readonly expected: Result; readonly difference?: undefined }
  | { readonly difference: (typeof DIFFERENCES)[number]; readonly client: Result }
);

const CASES = readFileSync(resolve(__dirname, '../../../pjs-core/tests/fixtures/patch_conformance.jsonl'), 'utf8')
  .trimEnd()
  .split('\n')
  // The fixture is a repository file; the Rust test checks its shape with `deny_unknown_fields`.
  .map((line) => JSON.parse(line) as Case);

describe('JsonReconstructor patch conformance', () => {
  test.each(CASES.map((entry) => [entry.name, entry] as const))('%s', (_name, entry) => {
    const reconstructor = new JsonReconstructor();
    reconstructor.processSkeleton({
      frame_type: FrameType.Skeleton,
      priority: Priority.Critical,
      payload: entry.start
    } as SkeletonFrame);

    const result = reconstructor.applyPatch({
      frame_type: FrameType.Patch,
      priority: Priority.High,
      payload: { patches: entry.patches.map(({ op, path, value }) => ({ operation: op, path, value })) }
    } as PatchFrame);

    const expected = entry.difference === undefined ? entry.expected : entry.client;
    expect(reconstructor.getCurrentState()).toEqual(expected.state);
    expect(result).toMatchObject({
      appliedPatches: entry.patches.length - expected.skipped,
      skippedPatches: expected.skipped
    });
  });

  test('has a case for every accepted difference and no other', () => {
    const used = new Set(CASES.flatMap((entry) => (entry.difference === undefined ? [] : [entry.difference])));

    expect([...used].sort()).toEqual([...DIFFERENCES].sort());
  });
});
