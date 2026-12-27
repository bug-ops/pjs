/**
 * WASM Backend Transport
 *
 * Local-first transport that uses WebAssembly for zero-latency JSON streaming.
 * This transport doesn't communicate with a server - instead it uses pjs-wasm
 * to parse and stream JSON data directly in the browser/Node.js.
 *
 * Use this for:
 * - Client-side JSON processing without server roundtrip
 * - Offline progressive rendering
 * - Embedding large JSON in the page with priority-based loading
 *
 * @example
 * ```typescript
 * import { PJSClient, TransportType } from '@pjson/node';
 *
 * const client = new PJSClient({ baseUrl: 'wasm://local', transport: TransportType.WASM });
 * const data = await client.stream('/', { data: { users: [{ id: 1 }] } });
 * ```
 */

import { ConnectResult, StreamOptions, Transport } from './base.js';
import { convertWasmFrame } from '../core/wasm-frame.js';
import { CompleteFrame, FrameType, PJSError, PJSErrorType, Priority, ResolvedClientConfig } from '../types/index.js';
import { toError } from '../utils/index.js';
import { loadWasmModule } from '../utils/wasm-loader.js';
import type { FrameData, PriorityStream, StreamStats } from 'pjs-wasm';

/**
 * Options for WASM backend streaming
 */
export interface WasmStreamOptions extends StreamOptions {
  /**
   * JSON text to stream; takes precedence over `data`. One of the two is required.
   */
  jsonData?: string;

  /**
   * Minimum priority threshold (1-255)
   * @default the configured `priorityThreshold`
   */
  minPriority?: number;
}

function freeStream(stream: PriorityStream): void {
  if (typeof stream.free === 'function') {
    stream.free();
  }
}

/** Runs a listener call; what it throws is kept on the pending rejection, which would otherwise hide it. */
function emitKeepingListenerError(run: StreamRun, emit: () => void): void {
  try {
    emit();
  } catch (thrown) {
    // Without an `error` listener, emitting the failure throws the failure itself.
    if (run.rejection && thrown !== run.rejection) run.rejection.originalError = toError(thrown);
    throw thrown;
  }
}

/** One `startStream` call whose `PriorityStream` the backend holds. */
interface StreamRun {
  readonly stream: PriorityStream;
  /** `start()` borrows the stream, so it must not be freed, until the phase is `returned`. */
  phase: 'delivering' | 'ending' | 'returned';
  /** What `startStream` rejects with: a stop during delivery, or the failure `onError` has emitted. */
  rejection?: PJSError;
}

/**
 * WASM Backend Transport
 *
 * Provides client-side JSON streaming using WebAssembly, with no server communication.
 */
export class WasmBackend extends Transport {
  private wasmModule: typeof import('pjs-wasm') | null = null;
  private currentRun?: StreamRun;
  private wasmAvailable = false;

  constructor(config: ResolvedClientConfig) {
    super(config);
  }

  /**
   * Initialize WASM module
   *
   * Unlike network transports, this loads the WASM module instead of
   * connecting to a server.
   */
  async connect(): Promise<ConnectResult> {
    if (this.isConnected) {
      return {
        sessionId: 'wasm-local',
        supportedFeatures: ['wasm', 'local-streaming', 'priority-streaming']
      };
    }

    try {
      this.wasmModule = await loadWasmModule();
      this.wasmAvailable = true;
      this.isConnected = true;

      if (this.config.debug) {
        const version = this.wasmModule.version();
        console.log(`[PJS WASM Backend] Initialized (v${version})`);
      }

      return {
        sessionId: 'wasm-local',
        supportedFeatures: ['wasm', 'local-streaming', 'priority-streaming']
      };

    } catch (error) {
      throw new PJSError(
        PJSErrorType.InitializationError,
        `Failed to initialize WASM backend: ${(error as Error).message}`,
        { error: (error as Error).message },
        error as Error
      );
    }
  }

  /**
   * Disconnect WASM backend (cleanup resources). A stream still being delivered
   * ends as with {@link stopStream}, and its `startStream` rejects with a
   * `ConnectionError` `Client disconnected`.
   */
  async disconnect(): Promise<void> {
    this.releaseRun(() => new PJSError(PJSErrorType.ConnectionError, 'Client disconnected'));

    this.isConnected = false;
    this.wasmAvailable = false;
    this.emitDisconnect();

    if (this.config.debug) {
      console.log('[PJS WASM Backend] Disconnected');
    }
  }

  /**
   * Start streaming JSON data locally using WASM
   *
   * @param endpoint - Stream identifier (not used for network, just for tracking)
   * @param options - Stream options including `jsonData` or `data`
   * @throws PJSError `StreamError` `Stream stopped` when {@link stopStream} is
   * called from a listener before the Complete frame; what that listener then
   * throws is the `originalError`.
   */
  async startStream(endpoint: string, options: WasmStreamOptions): Promise<void> {
    if (!this.isConnected) {
      throw new PJSError(
        PJSErrorType.ConnectionError,
        'WASM backend not initialized. Call connect() first.'
      );
    }

    const jsonData = options.jsonData
      ?? (options.data === undefined ? undefined : JSON.stringify(options.data));
    if (!jsonData) {
      throw new PJSError(
        PJSErrorType.ValidationError,
        'jsonData is required for WASM backend streaming (or pass data)'
      );
    }

    if (this.currentRun) {
      throw new PJSError(
        PJSErrorType.StreamError,
        'A stream is already active. Call stopStream() first.'
      );
    }

    if (!this.wasmModule) {
      throw new PJSError(
        PJSErrorType.ConnectionError,
        'WASM backend not initialized. Call connect() first.'
      );
    }

    let run: StreamRun | undefined;

    try {
      // Create priority stream
      const { PriorityStream } = this.wasmModule;
      run = { stream: new PriorityStream(), phase: 'delivering' };
      this.currentRun = run;

      const minPriority = options.minPriority ?? this.config.priorityThreshold;
      run.stream.setMinPriority(minPriority);
      this.registerCallbacks(run, endpoint, jsonData.length);

      // Start streaming
      if (this.config.debug) {
        console.log('[PJS WASM Backend] Starting stream:', {
          endpoint,
          jsonLength: jsonData.length,
          minPriority
        });
      }

      run.stream.start(jsonData);

    } catch (error) {
      if (run?.rejection) throw run.rejection;

      const pjsError = error instanceof PJSError
        ? error
        : new PJSError(
            PJSErrorType.StreamError,
            'Failed to start WASM stream',
            { endpoint },
            toError(error)
          );

      this.emitError(pjsError);
      throw pjsError;
    } finally {
      if (run) {
        run.phase = 'returned';
        // Detached by a stop during `start()`, which left freeing to this call.
        if (this.currentRun !== run) freeStream(run.stream);
      }
    }
  }

  private registerCallbacks(run: StreamRun, endpoint: string, jsonLength: number): void {
    // The module's own total is not the number of frames this backend emits.
    let framesEmitted = 0;
    // Held back until `onComplete`, so the stream ends with one Complete frame.
    let completion: CompleteFrame | undefined;
    run.stream.onFrame((frameData: FrameData) => {
      const frame = convertWasmFrame(frameData, 'wasm');
      if (frame.frame_type === FrameType.Complete) {
        completion = frame;
        return;
      }
      framesEmitted++;
      emitKeepingListenerError(run, () => this.emitFrame(frame));
      // Set here only by a stop; throwing unwinds `start()`, so the module delivers nothing more.
      if (run.rejection) throw run.rejection;
    });

    run.stream.onComplete((stats: StreamStats) => {
      run.phase = 'ending';
      if (this.config.debug) {
        console.log('[PJS WASM Backend] Stream complete:', {
          totalFrames: stats.totalFrames,
          patchFrames: stats.patchFrames,
          bytesProcessed: stats.bytesProcessed,
          durationMs: stats.durationMs
        });
      }

      this.emitFrame({
        frame_type: FrameType.Complete,
        priority: Priority.Background,
        ...completion,
        total_frames: framesEmitted + 1
      });
    });

    run.stream.onError((error: string) => {
      run.phase = 'ending';
      const failure = new PJSError(
        PJSErrorType.StreamError,
        `WASM streaming error: ${error}`,
        { endpoint, jsonLength }
      );
      run.rejection = failure;
      emitKeepingListenerError(run, () => this.emitError(failure));
    });
  }

  /**
   * Stop current stream. Safe to call from a listener during `startStream`: no
   * further frame is delivered and the pending `startStream` rejects.
   */
  async stopStream(): Promise<void> {
    if (this.releaseRun(() => new PJSError(PJSErrorType.StreamError, 'Stream stopped')) && this.config.debug) {
      console.log('[PJS WASM Backend] Stream stopped');
    }
  }

  /** Detaches the held stream, if any, and frees it unless `start()` still borrows it. */
  private releaseRun(reason: () => PJSError): boolean {
    const run = this.currentRun;
    if (!run) return false;
    this.currentRun = undefined;
    if (run.phase === 'delivering') {
      run.rejection = reason();
    } else if (run.phase === 'returned') {
      freeStream(run.stream);
    }
    return true;
  }

  /**
   * Check if WASM is available
   */
  isWasmAvailable(): boolean {
    return this.wasmAvailable;
  }

  /**
   * Get WASM module version
   */
  getWasmVersion(): string | null {
    return this.wasmModule && this.wasmModule.version
      ? this.wasmModule.version()
      : null;
  }
}

/**
 * Create and initialize WASM backend
 *
 * @param config - Client configuration
 * @returns Initialized WASM backend transport
 *
 * @example
 * ```typescript
 * import { createWasmBackend, Priority, TransportType } from '@pjson/node';
 *
 * const backend = await createWasmBackend({
 *   baseUrl: 'wasm://local',
 *   transport: TransportType.WASM,
 *   sessionId: 'local',
 *   headers: {},
 *   timeout: 30000,
 *   debug: true,
 *   priorityThreshold: Priority.Background,
 *   maxStreamBytes: 16 * 1024 * 1024,
 *   stateDelivery: 'live'
 * });
 *
 * backend.on('frame', (frame) => {
 *   console.log('Frame:', frame);
 * });
 *
 * await backend.startStream('my-data', {
 *   jsonData: '{"users": [{"id": 1}]}',
 *   sessionId: 'local',
 *   streamId: 'stream-1'
 * });
 * ```
 */
export async function createWasmBackend(
  config: ResolvedClientConfig
): Promise<WasmBackend> {
  const backend = new WasmBackend(config);
  await backend.connect();
  return backend;
}
