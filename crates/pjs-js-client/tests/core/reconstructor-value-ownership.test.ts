/**
 * The reconstructor owns its state: patch values are copied in (#980), nested
 * objects are merged in place (#1019) and `set`/`append` without a value are
 * skipped (#979).
 */

import { beforeEach, describe, expect, test } from '@jest/globals';
import { JsonReconstructor } from '../../src/core/json-reconstructor.js';
import { FrameType, JsonValue, PatchFrame, PatchOperation, SkeletonFrame } from '../../src/types/index.js';

const skeletonFrame = (payload: JsonValue): SkeletonFrame => ({
  frame_type: FrameType.Skeleton,
  priority: 100,
  payload,
  complete: false
});

const patchFrame = (...patches: PatchOperation[]): PatchFrame => ({
  frame_type: FrameType.Patch,
  priority: 50,
  payload: { patches }
});

describe('JsonReconstructor value ownership', () => {
  let reconstructor: JsonReconstructor;

  beforeEach(() => {
    reconstructor = new JsonReconstructor();
    reconstructor.processSkeleton(skeletonFrame({ a: null, list: [], big: {} }));
  });

  test.each([
    { name: 'set', path: '$.a', patch: (value: JsonValue) => ({ operation: 'set' as const, path: '$.a', value }) },
    { name: 'set creating parents', path: '$.x.y', patch: (value: JsonValue) => ({ operation: 'set' as const, path: '$.x.y', value }) },
    { name: 'append', path: '$.list[0]', patch: (value: JsonValue) => ({ operation: 'append' as const, path: '$.list', value: [value] }) },
    { name: 'merge', path: '$.big.a', patch: (value: JsonValue) => ({ operation: 'merge' as const, path: '$.big', value: { a: value } }) }
  ])('later patches leave the value object of an earlier $name unchanged', ({ path, patch }) => {
    const value = { list: [1] };
    reconstructor.applyPatch(patchFrame(patch(value)));

    const result = reconstructor.applyPatch(patchFrame({ operation: 'append', path: `${path}.list`, value: [2] }));

    expect(result.appliedPatches).toBe(1);
    expect(value).toEqual({ list: [1] });
  });

  test('a nested merge updates the existing object instead of copying it', () => {
    reconstructor.applyPatch(patchFrame({ operation: 'merge', path: '$.big', value: { first: 1 } }));
    const before = (reconstructor.getLiveState() as { big: object }).big;

    reconstructor.applyPatch(patchFrame({ operation: 'merge', path: '$.big', value: { second: 2 } }));
    const after = (reconstructor.getLiveState() as { big: object }).big;

    expect(after).toBe(before);
    expect(after).toEqual({ first: 1, second: 2 });
    expect(Object.getPrototypeOf(after)).toBeNull();
  });

  test.each([
    ['set', '$.a'],
    ['set', '$.missing.key'],
    ['set', '$'],
    ['append', '$.list'],
    ['append', '$']
  ] as const)('%s %s without a value is skipped', (operation, path) => {
    const before = reconstructor.getCurrentState();

    const result = reconstructor.applyPatch(patchFrame({ operation, path, value: undefined }));

    expect(result).toMatchObject({ appliedPatches: 0, skippedPatches: 1 });
    expect(reconstructor.getCurrentState()).toStrictEqual(before);
  });
});
