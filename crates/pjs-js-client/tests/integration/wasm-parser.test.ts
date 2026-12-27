/**
 * WasmParser Integration Tests
 *
 * Regression coverage for issue #338: WasmParser.stream() used to throw
 * immediately because `this.wasmModule` was never assigned in initialize().
 */

import { describe, test, expect, beforeEach, afterEach, jest } from '@jest/globals';
import { WasmParser } from '../../src/parser/wasm-parser.js';
import { FrameType, PJSError, PJSErrorType } from '../../src/types/index.js';
import { loadWasmModule } from '../../src/utils/wasm-loader.js';
import { describeWasmPkg } from './wasm-pkg.js';

describeWasmPkg('WasmParser Integration Tests', () => {
  let parser: WasmParser;

  beforeEach(() => {
    parser = new WasmParser();
  });

  afterEach(() => {
    parser.dispose();
  });

  test('should initialize WASM module successfully', async () => {
    const initialized = await parser.initialize();

    expect(initialized).toBe(true);
    expect(parser.isWasmAvailable()).toBe(true);
    expect(parser.getImplementation()).toBe('wasm');
  });

  test('should stream JSON with priority-based progressive delivery', async () => {
    await parser.initialize();

    const jsonData = JSON.stringify({
      id: 123,
      name: 'Alice',
      email: 'alice@example.com',
      bio: 'Software developer'
    });

    const frames: FrameType[] = [];
    let completeStats: { totalFrames: number; patchFrames: number; durationMs: number } | undefined;

    await parser.stream(
      jsonData,
      {
        onFrame: (frame) => {
          frames.push(frame.frame_type);
        },
        onComplete: (stats) => {
          completeStats = stats;
        },
        onError: (error) => {
          throw error;
        }
      },
      1
    );

    expect(frames.length).toBeGreaterThan(0);
    expect(frames).toContain(FrameType.Skeleton);
    expect(completeStats).toBeDefined();
    expect(completeStats?.totalFrames).toBeGreaterThan(0);
  });

  test('rejects once, reporting once, on invalid JSON', async () => {
    await parser.initialize();
    const errors: Error[] = [];

    const failure = parser.stream('{"invalid', { onError: (error) => errors.push(error) });

    await expect(failure).rejects.toMatchObject({
      type: PJSErrorType.StreamError,
      message: expect.stringContaining('Parse error')
    });
    expect(errors).toHaveLength(1);
  });

  test.each(['onFrame', 'onComplete'] as const)('rejects with the exception %s throws', async (name) => {
    await parser.initialize();
    const thrown = new Error('consumer bug');
    const callback = jest.fn(() => {
      throw thrown;
    });
    const onError = jest.fn();

    const failure = parser.stream('{"id":1,"bio":"x"}', { [name]: callback, onError });

    await expect(failure).rejects.toMatchObject({ type: PJSErrorType.StreamError, originalError: thrown });
    expect(callback).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledTimes(1);
  });

  test('passes a thrown PJSError on unwrapped', async () => {
    await parser.initialize();
    const thrown = new PJSError(PJSErrorType.ValidationError, 'refused by the consumer');
    const onError = jest.fn();

    const failure = parser.stream('{"id":1}', {
      onFrame: () => {
        throw thrown;
      },
      onError
    });

    await expect(failure).rejects.toBe(thrown);
    expect(onError).toHaveBeenCalledWith(thrown);
  });

  test.each([
    ['a clean run', '{"id":1}', () => {}],
    ['a rejected input', '{"invalid', () => {}],
    ['a throwing callback', '{"id":1}', () => {
      throw new Error('consumer bug');
    }]
  ])('frees the PriorityStream once after %s', async (_name, json, onFrame) => {
    await parser.initialize();
    const free = jest.spyOn((await loadWasmModule()).PriorityStream.prototype, 'free');

    await parser.stream(json, { onFrame }).catch(() => undefined);

    expect(free).toHaveBeenCalledTimes(1);
    free.mockRestore();
  });

  test('keeps a thrown non-Error value as the cause', async () => {
    await parser.initialize();

    const failure = parser.stream('{"id":1}', {
      onFrame: () => {
        throw 'plain string';
      }
    });

    await expect(failure).rejects.toMatchObject({
      originalError: expect.objectContaining({ message: 'plain string', cause: 'plain string' })
    });
  });
});

// Does not require the pjs-wasm binary — runs unconditionally. Exercises the
// early-return native-fallback guard, not the #338 bug itself; see
// tests/parser/wasm-parser.test.ts for #338's actual regression coverage.
describe('WasmParser (native fallback)', () => {
  test('should reject stream() when WASM is not available', async () => {
    const nativeParser = new WasmParser({ preferNative: true });
    await nativeParser.initialize();

    expect(nativeParser.isWasmAvailable()).toBe(false);
    await expect(
      nativeParser.stream('{"test": true}', {})
    ).rejects.toThrow('WASM not available');
  });
});
