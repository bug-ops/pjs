/**
 * JSON Reconstructor - Progressive JSON reconstruction from PJS frames
 *
 * Reconstructs complete JSON objects from skeleton and patch frames,
 * applying operations in priority order.
 */

import {
  DeepReadonly,
  isMissingValue,
  JsonValue,
  MAX_PATCH_PATH_DEPTH,
  PatchFrame,
  PatchOperationKind,
  SkeletonFrame
} from '../types/index.js';

import { estimateObjectSize } from '../utils/index.js';
import { exceedsPatchDepth, JsonPathSegment, tokenizeJsonPath } from './json-path.js';

/** The existing container and the key or index a patch path ends at. */
type PatchSlot = { parent: any; key: string | number };

/**
 * Reconstructs JSON objects from PJS frames using efficient patching
 */
export class JsonReconstructor {
  private state: any = null;
  private initialized = false;
  private complete = false;
  private patchesApplied = 0;

  constructor() {}

  /**
   * Process a skeleton frame to initialize the reconstructor state.
   */
  processSkeleton(frame: SkeletonFrame): { success: boolean; data?: any; error?: string } {
    if (this.initialized) {
      return { success: false, error: 'Reconstructor already initialized' };
    }

    if (frame.payload === undefined) {
      return { success: false, error: 'Skeleton frame missing payload field' };
    }

    if (exceedsPatchDepth(0, frame.payload)) {
      return { success: false, error: `Skeleton payload nests deeper than ${MAX_PATCH_PATH_DEPTH} levels` };
    }

    this.state = this.deepClone(frame.payload);
    this.initialized = true;

    return { success: true, data: frame.payload };
  }

  /**
   * Apply a patch frame to the current state. The state takes copies of the
   * patch values, so later patches leave the frame unchanged. A patch counted in
   * `skippedPatches` leaves the state unchanged, `set` and `append` without a
   * value are skipped, and only `set` creates missing parent objects. A patch whose path length plus value depth exceeds
   * `MAX_PATCH_PATH_DEPTH` is skipped, so one deep patch cannot build an
   * arbitrarily deep state.
   */
  applyPatch(frame: PatchFrame): {
    success: boolean;
    appliedPatches: number;
    skippedPatches: number;
    totalPatches: number;
    error?: string;
  } {
    const patches = frame.payload?.patches ?? [];
    const total = patches.length;

    if (!this.initialized) {
      return {
        success: false,
        appliedPatches: 0,
        skippedPatches: total,
        totalPatches: total,
        error: 'Reconstructor not initialized — call processSkeleton first'
      };
    }

    let applied = 0;
    let skipped = 0;

    for (const patch of patches) {
      const parsed = typeof patch.path === 'string' ? tokenizeJsonPath(patch.path) : null;
      if (
        parsed === null || !parsed.ok ||
        isMissingValue(patch.operation, patch.value) ||
        exceedsPatchDepth(parsed.segments.length, patch.value)
      ) {
        skipped++;
        continue;
      }

      const value: unknown = this.deepClone(patch.value);
      if (parsed.segments.length === 0) {
        if (this.applyRootPatch(patch.operation, value)) {
          applied++;
          this.patchesApplied++;
        } else {
          skipped++;
        }
        continue;
      }

      try {
        switch (patch.operation) {
          case 'set':
            this.setPatchValue(parsed.segments, value);
            break;
          case 'append':
            this.appendPatchValue(parsed.segments, value);
            break;
          case 'merge':
            this.mergePatchValue(parsed.segments, value);
            break;
          case 'delete':
            this.deletePatchValue(parsed.segments);
            break;
          case 'append_str':
            this.appendStrPatchValue(parsed.segments, value);
            break;
          default:
            skipped++;
            continue;
        }
        applied++;
        this.patchesApplied++;
      } catch {
        skipped++;
      }
    }

    return {
      success: applied > 0 || skipped === 0,
      appliedPatches: applied,
      skippedPatches: skipped,
      totalPatches: total
    };
  }

  /** Returns a deep clone of the current state, or null if not initialized. */
  getCurrentState(): any {
    if (this.state === null) return null;
    return this.deepClone(this.state);
  }

  /** The reconstructor's own state, without a copy; the caller must not modify it or keep it across patches. */
  getLiveState(): DeepReadonly<JsonValue> {
    return this.state;
  }

  /** Whether the stream has been marked complete. */
  isComplete(): boolean {
    return this.complete;
  }

  /** Mark the stream as complete. */
  markComplete(): void {
    this.complete = true;
  }

  /** Metadata about the current reconstructor state. */
  getMetadata(): {
    isInitialized: boolean;
    isComplete: boolean;
    patchesApplied: number;
    memoryUsage: number;
    estimatedSize: number;
  } {
    const size = this.state !== null ? estimateObjectSize(this.state) : 0;
    return {
      isInitialized: this.initialized,
      isComplete: this.complete,
      patchesApplied: this.patchesApplied,
      memoryUsage: size,
      estimatedSize: size
    };
  }

  /** Reset all state. */
  reset(): void {
    this.state = null;
    this.initialized = false;
    this.complete = false;
    this.patchesApplied = 0;
  }

  /** Applies a patch addressed at the root path `$`; `delete` is not meaningful there. */
  private applyRootPatch(operation: PatchOperationKind, value: unknown): boolean {
    switch (operation) {
      case 'append':
        if (!Array.isArray(this.state)) return false;
        JsonReconstructor.pushValue(this.state, value);
        return true;
      case 'append_str':
        if (typeof this.state !== 'string' || typeof value !== 'string') return false;
        this.state += value;
        return true;
      case 'set':
        this.state = value;
        return true;
      case 'merge':
        if (!JsonReconstructor.isPlainObject(this.state) || !JsonReconstructor.isPlainObject(value)) return false;
        JsonReconstructor.mergeInto(this.state, value);
        return true;
      default:
        return false;
    }
  }

  private static isPlainObject(value: unknown): value is Record<string, unknown> {
    return typeof value === 'object' && value !== null && !Array.isArray(value);
  }

  /** Shallow merge in place: its cost follows the size of `value`, not of `target`. */
  private static mergeInto(target: Record<string, unknown>, value: Record<string, unknown>): void {
    for (const [key, entry] of Object.entries(value)) {
      JsonReconstructor.defineOwn(target, key, entry);
    }
  }

  // Path resolution helpers

  private static ownValue(container: any, key: string | number): any {
    return Object.prototype.hasOwnProperty.call(container, key) ? container[key] : undefined;
  }

  private static defineOwn(container: any, key: string | number, value: unknown): void {
    Object.defineProperty(container, key, { value, writable: true, enumerable: true, configurable: true });
  }

  /** The only operation that creates parents: object keys, never array indices. */
  private setPatchValue(segments: readonly JsonPathSegment[], value: unknown): void {
    let current: unknown = this.state;
    for (let i = 0; i < segments.length - 1; i++) {
      const segment = segments[i];
      if (segment.kind === 'key' && JsonReconstructor.isPlainObject(current)) {
        // Checked here instead of in `childOf`, to look up each key once on the hot path.
        if (Object.prototype.hasOwnProperty.call(current, segment.key)) {
          current = current[segment.key];
          continue;
        }
        // Built detached and attached with one write, so a rejected patch leaves nothing behind.
        JsonReconstructor.defineOwn(current, segment.key, JsonReconstructor.wrapInObjects(segments.slice(i + 1), value));
        return;
      }
      current = JsonReconstructor.childOf(current, segment);
    }
    const { parent, key } = JsonReconstructor.slotIn(current, segments[segments.length - 1]);
    JsonReconstructor.defineOwn(parent, key, value);
  }

  private static wrapInObjects(segments: readonly JsonPathSegment[], value: unknown): unknown {
    return segments.reduceRight<unknown>((child, segment) => {
      if (segment.kind === 'index') {
        throw new Error(`Index out of range: ${segment.index}`);
      }
      const object: object = Object.create(null);
      JsonReconstructor.defineOwn(object, segment.key, child);
      return object;
    }, value);
  }

  private appendPatchValue(segments: readonly JsonPathSegment[], value: any): void {
    const { parent, key } = this.resolveSlot(segments);
    const target = JsonReconstructor.ownValue(parent, key);
    if (!Array.isArray(target)) {
      throw new Error('append target is not an array');
    }
    JsonReconstructor.pushValue(target, value);
  }

  private appendStrPatchValue(segments: readonly JsonPathSegment[], value: unknown): void {
    const { parent, key } = this.resolveSlot(segments);
    const existing = JsonReconstructor.ownValue(parent, key);
    if (typeof existing !== 'string' || typeof value !== 'string') {
      throw new Error('append_str target is not a string');
    }
    JsonReconstructor.defineOwn(parent, key, existing + value);
  }

  /** Pushes the elements of an array value, or a scalar value once. */
  private static pushValue(target: unknown[], value: unknown): void {
    if (Array.isArray(value)) {
      // A loop, not push(...value): spreading a very large array overflows the call stack.
      for (const element of value) target.push(element);
    } else {
      target.push(value);
    }
  }

  private mergePatchValue(segments: readonly JsonPathSegment[], value: any): void {
    const { parent, key } = this.resolveSlot(segments);
    const existing = JsonReconstructor.ownValue(parent, key);
    if (!JsonReconstructor.isPlainObject(existing) || !JsonReconstructor.isPlainObject(value)) {
      throw new Error('merge target is not an object');
    }
    JsonReconstructor.mergeInto(existing, value);
  }

  private deletePatchValue(segments: readonly JsonPathSegment[]): void {
    const { parent, key } = this.resolveSlot(segments);
    if (Array.isArray(parent)) {
      if (typeof key === 'number') parent.splice(key, 1);
    } else if (Object.prototype.hasOwnProperty.call(parent, key)) {
      // eslint-disable-next-line @typescript-eslint/no-dynamic-delete
      delete parent[key];
    }
  }

  /**
   * Resolves the container and key addressed by a non-empty segment list.
   * Every parent and every index must already exist; nothing is created.
   */
  private resolveSlot(segments: readonly JsonPathSegment[]): PatchSlot {
    let current: unknown = this.state;
    const last = segments.length - 1;

    for (let i = 0; i < last; i++) {
      current = JsonReconstructor.childOf(current, segments[i]);
    }

    return JsonReconstructor.slotIn(current, segments[last]);
  }

  private static slotIn(current: unknown, tail: JsonPathSegment): PatchSlot {
    if (tail.kind === 'index') {
      JsonReconstructor.elementAt(current, tail.index);
      return { parent: current, key: tail.index };
    }
    if (!JsonReconstructor.isPlainObject(current)) {
      throw new Error(`Path segment is not an object: ${tail.key}`);
    }
    return { parent: current, key: tail.key };
  }

  private static childOf(container: unknown, segment: JsonPathSegment): unknown {
    if (segment.kind === 'index') {
      return JsonReconstructor.elementAt(container, segment.index);
    }
    if (!JsonReconstructor.isPlainObject(container)) {
      throw new Error(`Path segment is not an object: ${segment.key}`);
    }
    if (!Object.prototype.hasOwnProperty.call(container, segment.key)) {
      throw new Error(`Path segment not found: ${segment.key}`);
    }
    return container[segment.key];
  }

  private static elementAt(container: unknown, index: number): any {
    if (!Array.isArray(container) || index >= container.length) {
      throw new Error(`Index out of range: ${index}`);
    }
    return container[index];
  }

  // Plain loops with the primitive check inlined: this copy dominates `applyPatch` for large values.
  private deepClone<T>(obj: T): T {
    if (obj === null || typeof obj !== 'object') return obj;
    if (obj instanceof Date) return new Date(obj.getTime()) as T;
    if (Array.isArray(obj)) {
      const source = obj as unknown[];
      const items = new Array<unknown>(source.length);
      for (let i = 0; i < source.length; i++) {
        const item = source[i];
        items[i] = typeof item === 'object' && item !== null ? this.deepClone(item) : item;
      }
      return items as T;
    }
    const source = obj as Record<string, unknown>;
    // Object.create(null) produces a prototype-free object, preventing prototype
    // pollution if user-controlled keys like __proto__ appear in the data.
    const cloned: Record<string, unknown> = Object.create(null);
    const keys = Object.keys(source);
    for (let i = 0; i < keys.length; i++) {
      const item = source[keys[i]];
      cloned[keys[i]] = typeof item === 'object' && item !== null ? this.deepClone(item) : item;
    }
    return cloned as T;
  }
}
