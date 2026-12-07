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
import { Frame, FrameType, PJSError, PJSErrorType, Priority, ResolvedClientConfig } from '../types/index.js';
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

/**
 * WASM Backend Transport
 *
 * Provides client-side JSON streaming using WebAssembly, with no server communication.
 */
export class WasmBackend extends Transport {
  private wasmModule: typeof import('pjs-wasm') | null = null;
  private currentStream: PriorityStream | null = null;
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
   * Disconnect WASM backend (cleanup resources)
   */
  async disconnect(): Promise<void> {
    if (this.currentStream) {
      // Free WASM resources
      if (typeof this.currentStream.free === 'function') {
        this.currentStream.free();
      }
      this.currentStream = null;
    }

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

    if (this.currentStream) {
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

    try {
      // Create priority stream
      const { PriorityStream } = this.wasmModule;
      const stream = new PriorityStream();
      this.currentStream = stream;

      const minPriority = options.minPriority ?? this.config.priorityThreshold;
      stream.setMinPriority(minPriority);

      // The module's own total is not the number of frames this backend emits.
      let framesEmitted = 0;
      stream.onFrame((frameData: FrameData) => {
        const frame = this.convertWasmFrame(frameData);
        framesEmitted++;
        this.emitFrame(frame);
      });

      stream.onComplete((stats: StreamStats) => {
        if (this.config.debug) {
          console.log('[PJS WASM Backend] Stream complete:', {
            totalFrames: stats.totalFrames,
            patchFrames: stats.patchFrames,
            bytesProcessed: stats.bytesProcessed,
            durationMs: stats.durationMs
          });
        }

        // Emit complete frame
        this.emitFrame({
          frame_type: FrameType.Complete,
          priority: Priority.Background,
          total_frames: framesEmitted + 1
        });
      });

      stream.onError((error: string) => {
        const pjsError = new PJSError(
          PJSErrorType.StreamError,
          `WASM streaming error: ${error}`,
          { endpoint, jsonLength: jsonData.length }
        );
        this.emitError(pjsError);
      });

      // Start streaming
      if (this.config.debug) {
        console.log('[PJS WASM Backend] Starting stream:', {
          endpoint,
          jsonLength: jsonData.length,
          minPriority
        });
      }

      stream.start(jsonData);

    } catch (error) {
      const pjsError = error instanceof PJSError
        ? error
        : new PJSError(
            PJSErrorType.StreamError,
            'Failed to start WASM stream',
            { endpoint, error: (error as Error).message }
          );

      this.emitError(pjsError);
      throw pjsError;
    }
  }

  /**
   * Stop current stream
   */
  async stopStream(): Promise<void> {
    if (this.currentStream) {
      // Free WASM resources
      if (typeof this.currentStream.free === 'function') {
        this.currentStream.free();
      }
      this.currentStream = null;

      if (this.config.debug) {
        console.log('[PJS WASM Backend] Stream stopped');
      }
    }
  }

  /**
   * Convert WASM FrameData to PJS Frame format
   */
  private convertWasmFrame(frameData: FrameData): Frame {
    const frameType = this.mapFrameType(frameData.type);

    // Parse payload
    let payload: any;
    try {
      payload = JSON.parse(frameData.payload);
    } catch (error) {
      throw new PJSError(
        PJSErrorType.ParseError,
        'Failed to parse WASM frame payload',
        { frameType: frameData.type, error: (error as Error).message }
      );
    }

    // Convert to PJS Frame format
    if (frameType === FrameType.Skeleton) {
      return {
        frame_type: FrameType.Skeleton,
        priority: frameData.priority,
        sequence: Number(frameData.sequence),
        payload,
        complete: false,
        metadata: {
          source: 'wasm'
        }
      };
    } else if (frameType === FrameType.Patch) {
      return {
        frame_type: FrameType.Patch,
        priority: frameData.priority,
        sequence: Number(frameData.sequence),
        payload: { patches: payload.patches || [] },
        metadata: {
          source: 'wasm'
        }
      };
    } else {
      // Complete frame
      return {
        frame_type: FrameType.Complete,
        priority: frameData.priority,
        sequence: Number(frameData.sequence),
        metadata: {
          source: 'wasm'
        }
      };
    }
  }

  /**
   * Map WASM frame type string to PJS FrameType enum
   */
  private mapFrameType(wasmType: string): FrameType {
    switch (wasmType.toLowerCase()) {
      case 'skeleton':
        return FrameType.Skeleton;
      case 'patch':
        return FrameType.Patch;
      case 'complete':
        return FrameType.Complete;
      default:
        throw new PJSError(
          PJSErrorType.ValidationError,
          `Unknown WASM frame type: ${wasmType}`
        );
    }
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
