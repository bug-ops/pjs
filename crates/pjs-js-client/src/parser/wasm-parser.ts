/**
 * WASM Parser Integration
 *
 * Optional WebAssembly-accelerated JSON parsing using pjs-wasm.
 * Falls back to native JSON.parse() if WASM is not available.
 *
 * Supports both simple parsing and priority-based streaming:
 * - parse(): Single-call JSON parsing
 * - stream(): Progressive frame delivery with callbacks
 */

import { convertWasmFrame } from '../core/wasm-frame.js';
import { Frame, PJSError, PJSErrorType } from '../types/index.js';
import { toError } from '../utils/index.js';
import { loadWasmModule } from '../utils/wasm-loader.js';
import type { FrameData, PriorityStream, StreamStats } from 'pjs-wasm';

export interface WasmParserOptions {
  debug?: boolean;
  preferNative?: boolean; // Force use of native JSON.parse
}

export interface StreamingCallbacks {
  onFrame?: (frame: Frame) => void;
  onComplete?: (stats: { totalFrames: number; patchFrames: number; durationMs: number }) => void;
  onError?: (error: Error) => void;
}

/**
 * WASM Parser instance
 *
 * Provides high-performance JSON parsing using Rust-based WASM module.
 */
export class WasmParser {
  private parser: any = null;
  private wasmModule: typeof import('pjs-wasm') | null = null;
  private wasmAvailable = false;
  private initError: Error | null = null;
  private options: Required<WasmParserOptions>;

  constructor(options: WasmParserOptions = {}) {
    this.options = {
      debug: false,
      preferNative: false,
      ...options
    };
  }

  /**
   * Initialize WASM module (async)
   *
   * @returns true if WASM initialized successfully, false if falling back to native
   */
  async initialize(): Promise<boolean> {
    if (this.options.preferNative) {
      if (this.options.debug) {
        console.log('[PJS WASM] Using native JSON.parse (preferNative=true)');
      }
      return false;
    }

    try {
      // Dynamic import - won't fail if pjs-wasm is not installed
      const wasmModule = await loadWasmModule();
      this.wasmModule = wasmModule;

      // Create parser instance
      this.parser = new wasmModule.PjsParser();
      this.wasmAvailable = true;

      if (this.options.debug) {
        const version = wasmModule.version();
        console.log(`[PJS WASM] Initialized successfully (v${version})`);
      }

      return true;

    } catch (error) {
      if (this.options.debug) {
        console.warn('[PJS WASM] Not available, falling back to native JSON.parse:', error);
      }
      this.wasmAvailable = false;
      this.initError = error as Error;
      return false;
    }
  }

  /**
   * Parse JSON string
   *
   * @param jsonString - JSON string to parse
   * @returns Parsed JSON as plain values, with `JSON.parse` number semantics on both backends
   * @throws PJSError if parsing fails
   */
  parse<T = any>(jsonString: string): T {
    try {
      if (this.wasmAvailable && this.parser) {
        // Use WASM parser
        return this.parser.parse(jsonString);
      } else {
        // Fallback to native JSON.parse
        return JSON.parse(jsonString);
      }
    } catch (error) {
      throw new PJSError(
        PJSErrorType.ParseError,
        'Failed to parse JSON',
        { inputLength: jsonString.length },
        error as Error
      );
    }
  }

  /**
   * Check if WASM is available and initialized
   */
  isWasmAvailable(): boolean {
    return this.wasmAvailable;
  }

  /**
   * Get parser implementation name
   */
  getImplementation(): 'wasm' | 'native' {
    return this.wasmAvailable ? 'wasm' : 'native';
  }

  /**
   * Stream JSON with priority-based progressive delivery
   *
   * Uses PriorityStream from pjs-wasm for callback-based frame delivery. All
   * callbacks run before the returned promise settles.
   *
   * @param jsonString - JSON string to stream
   * @param callbacks - Callbacks for frame, complete, and error events
   * @param minPriority - Minimum priority threshold (1-255, default 1)
   * @throws PJSError `InitializationError` without WASM. Otherwise the promise
   * rejects once, after `onError`, with `StreamError` when the input is
   * rejected or a callback throws (its exception is the `originalError`; a
   * thrown non-`Error` value is that error's `cause`), and delivery stops there. A thrown `PJSError` is passed on unchanged.
   *
   * @example
   * ```typescript
   * const parser = await createWasmParser();
   *
   * await parser.stream(largeJson, {
   *   onFrame: (frame) => {
   *     console.log('Frame:', frame.frame_type, 'priority:', frame.priority);
   *     updateUI(frame);
   *   },
   *   onComplete: (stats) => {
   *     console.log('Complete!', stats);
   *   },
   *   onError: (error) => {
   *     console.error('Stream error:', error);
   *   }
   * }, 50); // Only frames with priority >= 50
   * ```
   */
  stream(
    jsonString: string,
    callbacks: StreamingCallbacks,
    minPriority: number = 1
  ): Promise<void> {
    // `deliver` is synchronous; the executor turns what it throws into a rejection.
    return new Promise<void>((resolve) => {
      this.deliver(jsonString, callbacks, minPriority);
      resolve();
    });
  }

  /** Runs one `PriorityStream` to its end, reporting a failure to `onError` and throwing it. */
  private deliver(jsonString: string, callbacks: StreamingCallbacks, minPriority: number): void {
    if (!this.wasmAvailable || !this.wasmModule) {
      throw new PJSError(
        PJSErrorType.InitializationError,
        this.initError
          ? `WASM not available. Cannot use streaming API without WASM: ${this.initError.message}`
          : 'WASM not available. Cannot use streaming API without WASM.',
        undefined,
        this.initError ?? undefined
      );
    }

    const stream: PriorityStream = new this.wasmModule.PriorityStream();
    let reported: string | undefined;

    try {
      stream.setMinPriority(minPriority);
      stream.onFrame((frameData: FrameData) => {
        callbacks.onFrame?.(convertWasmFrame(frameData, 'wasm-parser'));
      });
      stream.onComplete((stats: StreamStats) => {
        callbacks.onComplete?.({
          totalFrames: stats.totalFrames,
          patchFrames: stats.patchFrames,
          durationMs: stats.durationMs
        });
      });
      stream.onError((error: string) => {
        reported = error;
      });

      stream.start(jsonString);
    } catch (thrown) {
      const failure = thrown instanceof PJSError
        ? thrown
        : new PJSError(
            PJSErrorType.StreamError,
            reported === undefined ? 'WASM streaming failed' : `WASM streaming error: ${reported}`,
            { jsonLength: jsonString.length },
            toError(thrown)
          );
      callbacks.onError?.(failure);
      throw failure;
    } finally {
      // Only here: `start()` borrows the stream while it runs the callbacks.
      stream.free();
    }
  }

  /**
   * Dispose of WASM resources
   */
  dispose(): void {
    if (this.parser && typeof this.parser.free === 'function') {
      this.parser.free();
      this.parser = null;
    }
    this.wasmAvailable = false;
  }
}

/**
 * Create and initialize a WASM parser
 *
 * @param options - Parser options
 * @returns Initialized parser instance
 *
 * @example
 * ```typescript
 * const parser = await createWasmParser({ debug: true });
 * const data = parser.parse('{"name": "test"}');
 * console.log(`Using ${parser.getImplementation()} parser`);
 * ```
 */
export async function createWasmParser(
  options: WasmParserOptions = {}
): Promise<WasmParser> {
  const parser = new WasmParser(options);
  await parser.initialize();
  return parser;
}
