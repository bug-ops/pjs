/**
 * PJS Client - Main client class for Priority JSON Streaming Protocol
 * 
 * This is the primary entry point for using PJS in JavaScript/TypeScript applications.
 * It handles connection management, frame processing, and progressive JSON reconstruction.
 */

import {
  DeepReadonly,
  DEFAULT_MAX_STREAM_BYTES,
  Frame,
  FrameType,
  JsonValue,
  PJSClientConfig,
  PJSError,
  PJSErrorType,
  PJSEvent,
  PJSEventData,
  Priority,
  ProgressInfo,
  ResolvedClientConfig,
  StreamOptions,
  StreamStats,
  TransportType
} from '../types/index.js';
import { Emitter } from './emitter.js';
import { FrameProcessor } from './frame-processor.js';
import { JsonReconstructor } from './json-reconstructor.js';
import { HttpTransport } from '../transport/http.js';
import { WebSocketTransport } from '../transport/websocket.js';
import { SSETransport } from '../transport/sse.js';
import { WasmBackend } from '../transport/wasm-backend.js';
import { SHUTDOWN_EVENT, Transport } from '../transport/base.js';
import { parseMaxStreamBytes } from '../transport/limits.js';

/** Statistics of this many finished streams are kept; older ones are dropped. */
const MAX_FINISHED_STREAM_STATS = 100;

type ClientEvents = { [K in keyof PJSEventData]: [data: PJSEventData[K]] };

/**
 * Main PJS client class providing high-level API for streaming JSON
 */
export class PJSClient extends Emitter<ClientEvents> {
  private config: ResolvedClientConfig;
  private _transport: Transport;
  private get transport(): Transport { return this._transport; }
  private frameProcessor: FrameProcessor;
  private sessionId?: string;
  private isConnected = false;
  /** The `disconnect()` still waiting for the transport, if any. */
  private closing?: Promise<void>;
  private streams = new Map<string, StreamStats>();
  /** Ids of finished streams in `streams`, oldest first. */
  private finishedStreams: string[] = [];

  constructor(config: PJSClientConfig) {
    super();

    // Validate and set default configuration
    this.config = this.validateAndNormalizeConfig(config);

    // Initialize components
    this.frameProcessor = new FrameProcessor();

    // Initialize transport based on configuration
    this._transport = this.createTransport();

    // Prevent unhandled 'error' event crashes when no user listener is registered
    this.on(PJSEvent.Error, () => {});

    // Set up event handlers
    this.setupEventHandlers();
    
    if (this.config.debug) {
      console.log('[PJS] Client initialized with config:', this.config);
    }
  }

  /**
   * Connect to PJS server and establish session
   */
  async connect(): Promise<string> {
    // A failed disconnect() has already rejected its own caller; connecting again is still allowed.
    // Awaited only when pending, so an ordinary connect() still opens the transport synchronously.
    if (this.closing) await this.closing.catch(() => undefined);
    try {
      if (this.isConnected) {
        throw new PJSError(
          PJSErrorType.ConnectionError,
          'Client is already connected'
        );
      }

      const sessionData = await this.transport.connect();
      this.sessionId = sessionData.sessionId || this.config.sessionId;
      this.isConnected = true;

      this.emit(PJSEvent.Connected, { sessionId: this.sessionId });
      
      if (this.config.debug) {
        console.log('[PJS] Connected with session:', this.sessionId);
      }

      return this.sessionId;
    } catch (error) {
      const pjsError = error instanceof PJSError 
        ? error 
        : new PJSError(
            PJSErrorType.ConnectionError, 
            'Failed to connect to PJS server',
            undefined,
            error as Error
          );
      
      this.emit(PJSEvent.Error, { error: pjsError, context: 'connect' });
      throw pjsError;
    }
  }

  /**
   * Disconnect from server. The client reports itself disconnected at once;
   * the promise settles when the transport has released the server session,
   * and `connect()`, `stream()` and further `disconnect()` calls wait for it.
   */
  disconnect(): Promise<void> {
    if (this.closing) return this.closing;
    if (!this.isConnected) return Promise.resolve();
    this.closing = this.closeTransport().finally(() => {
      this.closing = undefined;
    });
    return this.closing;
  }

  private async closeTransport(): Promise<void> {
    this.isConnected = false;
    this.sessionId = undefined;
    this.streams.clear();
    this.finishedStreams = [];
    try {
      await this.transport.disconnect();

      this.emit(PJSEvent.Disconnected, {});
      
      if (this.config.debug) {
        console.log('[PJS] Disconnected from server');
      }
    } catch (error) {
      const pjsError = new PJSError(
        PJSErrorType.ConnectionError,
        'Error during disconnect',
        undefined,
        error as Error
      );
      
      this.emit(PJSEvent.Error, { error: pjsError, context: 'disconnect' });
      throw pjsError;
    }
  }

  /**
   * Stream JSON data from server endpoint
   * 
   * @param endpoint - Server endpoint to stream from
   * @param options - Streaming options
   * @returns Promise resolving to complete JSON data
   */
  async stream<T = any>(endpoint: string, options: StreamOptions = {}): Promise<T> {
    if (!this.isConnected) {
      await this.connect();
    }

    const streamId = this.generateStreamId();

    // Initialize stream statistics
    const streamStats: StreamStats = {
      streamId,
      startTime: Date.now(),
      totalFrames: 0,
      priorityDistribution: {},
      performance: {
        timeToFirstFrame: 0,
        timeToSkeleton: 0,
        timeToCompletion: 0,
        throughputMbps: 0,
        framesPerSecond: 0,
        memoryStats: {
          totalAllocated: 0,
          totalReferenced: 0,
          efficiency: 0,
          peakUsage: 0
        }
      }
    };
    
    this.streams.set(streamId, streamStats);

    try {
      return await this.processStream<T>(endpoint, streamId, options);
    } catch (error) {
      const pjsError = error instanceof PJSError
        ? error
        : new PJSError(
            PJSErrorType.ProtocolError,
            `Stream failed for endpoint: ${endpoint}`,
            { endpoint, streamId },
            error as Error
          );
      this.emit(PJSEvent.Error, { error: pjsError, context: 'stream' });
      throw pjsError;
    } finally {
      streamStats.endTime = Date.now();
      this.retireStreamStats(streamId);
    }
  }

  /**
   * Statistics of the running streams and of the last 100 finished ones.
   */
  getStreamStats(): StreamStats[] {
    return Array.from(this.streams.values());
  }

  /**
   * Get current session ID
   */
  getSessionId(): string | undefined {
    return this.sessionId;
  }

  /**
   * Check if client is connected
   */
  isClientConnected(): boolean {
    return this.isConnected;
  }

  // Private methods

  private retireStreamStats(streamId: string): void {
    // A disconnect() during the stream has already dropped its entry.
    if (!this.streams.has(streamId)) return;
    this.finishedStreams.push(streamId);
    if (this.finishedStreams.length > MAX_FINISHED_STREAM_STATS) {
      this.streams.delete(this.finishedStreams.shift() as string); // non-empty: length was just checked
    }
  }

  private validateAndNormalizeConfig(config: PJSClientConfig): ResolvedClientConfig {
    if (!config.baseUrl) {
      throw new PJSError(
        PJSErrorType.ConfigurationError,
        'baseUrl is required in client configuration'
      );
    }

    return {
      baseUrl: config.baseUrl.replace(/\/$/, ''), // Remove trailing slash
      transport: config.transport ?? TransportType.HTTP,
      sessionId: config.sessionId ?? '',
      headers: config.headers ?? {},
      webSocketTicket: config.webSocketTicket,
      timeout: config.timeout ?? 30000,
      debug: config.debug ?? false,
      priorityThreshold: config.priorityThreshold ?? Priority.Background,
      maxStreamBytes: parseMaxStreamBytes(config.maxStreamBytes ?? DEFAULT_MAX_STREAM_BYTES),
      stateDelivery: config.stateDelivery ?? 'live'
    };
  }

  private createTransport(): Transport {
    switch (this.config.transport) {
      case TransportType.HTTP:
        return new HttpTransport(this.config);
      case TransportType.WebSocket:
        return new WebSocketTransport(this.config);
      case TransportType.ServerSentEvents:
        return new SSETransport(this.config);
      case TransportType.WASM:
        return new WasmBackend(this.config);
      default:
        throw new PJSError(
          PJSErrorType.ConfigurationError,
          `Unsupported transport type: ${this.config.transport}`
        );
    }
  }

  private setupEventHandlers(): void {
    this.transport.on('frame', (frame: Frame) => {
      this.handleFrame(frame);
    });

    this.transport.on('error', (error: Error) => {
      this.emit(PJSEvent.Error, {
        error: new PJSError(
          PJSErrorType.ConnectionError,
          'Transport error',
          undefined,
          error
        ),
        context: 'transport'
      });
    });

    this.transport.on(SHUTDOWN_EVENT, () => {
      this.isConnected = false;
      this.emitIsolated(PJSEvent.ServerShutdown, {});
      this.emitIsolated(PJSEvent.Disconnected, { reason: 'server shutdown' });
    });

    this.transport.on('disconnect', () => {
      this.isConnected = false;
      this.emit(PJSEvent.Disconnected, { reason: 'Transport disconnected' });
    });

    // Validate frames and emit errors for invalid frames
    this.on(PJSEvent.FrameReceived, ({ frame }) => {
      const validation = this.frameProcessor.validateFrame(frame);
      if (!validation.isValid) {
        this.emit(PJSEvent.Error, {
          error: new PJSError(
            PJSErrorType.ValidationError,
            `Invalid frame: ${validation.errors.join(', ')}`
          ),
          context: 'frame_validation'
        });
      }
    });
  }

  /** Emits an event; a throwing listener is reported as an `Error` event instead of propagating. */
  private emitIsolated<K extends keyof ClientEvents>(event: K, ...args: ClientEvents[K]): void {
    try {
      this.emit(event, ...args);
    } catch (error) {
      this.emit(PJSEvent.Error, {
        error: new PJSError(
          PJSErrorType.ProtocolError,
          `Listener for ${event} threw`,
          { event },
          error as Error
        ),
        context: 'listener'
      });
    }
  }

  private async processStream<T>(
    endpoint: string, 
    streamId: string, 
    options: StreamOptions
  ): Promise<T> {
    const stats = this.streams.get(streamId)!;
    let result: T | undefined;
    let skeletonReceived = false;
    const progressInfo: ProgressInfo = {
      framesReceived: 0,
      elapsedTime: 0,
      prioritiesReceived: []
    };

    // Per-stream reconstructor so concurrent streams don't share state
    const reconstructor = new JsonReconstructor();
    const frameState = (): DeepReadonly<JsonValue> =>
      this.config.stateDelivery === 'live' ? reconstructor.getLiveState() : reconstructor.getCurrentState();

    // A frame callback may call stream() while the WASM module is still inside start(). Yield so that
    // this stream neither frees the running one nor receives its remaining frames.
    if (this.transport instanceof WasmBackend) await Promise.resolve();

    return new Promise<T>((resolve, reject) => {
      let settled = false;

      const finish = (value?: T, error?: any) => {
        if (settled) return;
        settled = true;
        clearTimeout(timeout);
        this.removeListener(PJSEvent.FrameReceived, frameReceivedHandler);
        this.transport.removeListener(SHUTDOWN_EVENT, shutdownHandler);
        if (error !== undefined) {
          // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forwards the transport's rejection reason unchanged
          reject(error);
        } else {
          resolve(value!);
        }
      };

      const frameReceivedHandler = ({ frame }: { frame: Frame }) => {
        // Validate frame before processing
        const validation = this.frameProcessor.validateFrame(frame);
        if (!validation.isValid) {
          finish(undefined, new PJSError(
            PJSErrorType.ValidationError,
            `Invalid frame: ${validation.errors.join(', ')}`
          ));
          return;
        }

        try {
          stats.totalFrames++;
          progressInfo.framesReceived++;
          progressInfo.elapsedTime = Date.now() - stats.startTime;

          stats.priorityDistribution[frame.priority] =
            (stats.priorityDistribution[frame.priority] ?? 0) + 1;

          if (!progressInfo.prioritiesReceived.includes(frame.priority)) {
            progressInfo.prioritiesReceived.push(frame.priority);
          }

          if (frame.frame_type === FrameType.Skeleton) {
            if (!skeletonReceived) {
              stats.performance.timeToFirstFrame = progressInfo.elapsedTime;
              stats.performance.timeToSkeleton = progressInfo.elapsedTime;
              skeletonReceived = true;
            }

            const skeletonResult = reconstructor.processSkeleton(frame);
            const view = skeletonResult.success ? frameState() : undefined;

            this.emit(PJSEvent.SkeletonReady, {
              data: view,
              processingTime: progressInfo.elapsedTime
            });

            if (options.onRender) {
              void options.onRender(view, {
                priority: frame.priority,
                isComplete: false,
                progress: progressInfo
              });
            }

          } else if (frame.frame_type === FrameType.Patch) {
            if (!skeletonReceived) {
              throw new PJSError(PJSErrorType.ProtocolError, 'Received patch frame before skeleton');
            }

            const applied = reconstructor.applyPatch(frame);
            const view = frameState();

            // Emit one PatchApplied per frame (not per operation)
            const patches = frame.payload.patches;
            if (patches.length > 0) {
              this.emit(PJSEvent.PatchApplied, {
                patch: patches[0],
                path: patches[0].path,
                priority: frame.priority,
                resultingData: view,
                appliedPatches: applied.appliedPatches,
                skippedPatches: applied.skippedPatches
              });
            }

            if (options.onRender) {
              void options.onRender(view, {
                priority: frame.priority,
                isComplete: false,
                progress: progressInfo
              });
            }

          } else if (frame.frame_type === FrameType.Complete) {
            // A once-cloned state: the stream() result and the Complete notifications share it.
            const finalState = skeletonReceived ? reconstructor.getCurrentState() : undefined;
            result = finalState;
            stats.performance.timeToCompletion = progressInfo.elapsedTime;
            const totalTime = progressInfo.elapsedTime / 1000;
            stats.performance.framesPerSecond = stats.totalFrames / totalTime;

            if (frame.total_frames) {
              progressInfo.totalFrames = frame.total_frames;
            }
            progressInfo.completionPercentage = 100;

            this.emit(PJSEvent.StreamComplete, {
              data: finalState,
              stats: progressInfo,
              totalTime: progressInfo.elapsedTime
            });

            if (options.onRender) {
              void options.onRender(finalState, {
                priority: frame.priority,
                isComplete: true,
                progress: progressInfo
              });
            }

            this.emit(PJSEvent.ProgressUpdate, progressInfo);
            if (options.onProgress) {
              void options.onProgress(progressInfo);
            }

            finish(result);
            return;
          }

          this.emit(PJSEvent.ProgressUpdate, progressInfo);
          if (options.onProgress) {
            void options.onProgress(progressInfo);
          }

        } catch (err) {
          finish(undefined, err instanceof PJSError ? err : new PJSError(
            PJSErrorType.ProtocolError,
            'Error processing frame',
            { streamId },
            err as Error
          ));
        }
      };

      const timeout = setTimeout(() => {
        finish(undefined, new PJSError(
          PJSErrorType.TimeoutError,
          `Stream timeout after ${options.timeout || this.config.timeout}ms`,
          { endpoint, streamId }
        ));
      }, options.timeout || this.config.timeout);

      const shutdownHandler = () => {
        finish(undefined, new PJSError(
          PJSErrorType.ServerShutdown,
          'Server shut down during stream',
          { endpoint, streamId }
        ));
      };

      this.on(PJSEvent.FrameReceived, frameReceivedHandler);
      this.transport.on(SHUTDOWN_EVENT, shutdownHandler);

      // WASM streams run to completion inside startStream(), so a held one is finished and only blocks the next.
      if (this.transport instanceof WasmBackend) void this.transport.stopStream();

      this.transport.startStream(endpoint, {
        sessionId: this.sessionId!,
        streamId,
        data: options.data,
        queryParams: options.queryParams,
        headers: options.headers
      }).then(() => {
        if (this.config.debug) {
          console.log(`[PJS] Started stream ${streamId} for endpoint: ${endpoint}`);
        }
      }).catch((err) => {
        finish(undefined, err);
      });
    });
  }

  private handleFrame(frame: Frame): void {
    this.emit(PJSEvent.FrameReceived, { frame });
    
    if (this.config.debug) {
      console.log('[PJS] Received frame:', {
        frame_type: frame.frame_type,
        priority: frame.priority,
        timestamp: frame.timestamp
      });
    }
  }

  private generateStreamId(): string {
    return `stream_${Date.now()}_${Math.random().toString(36).substr(2, 9)}`;
  }
}

/**
 * Create a PJS client with smart defaults based on environment
 */
export function createPJSClient(config: PJSClientConfig): PJSClient {
  // Auto-detect best transport based on environment and URL
  if (!config.transport) {
    if (typeof WebSocket !== 'undefined' && config.baseUrl.startsWith('ws')) {
      config.transport = TransportType.WebSocket;
    } else if (typeof EventSource !== 'undefined') {
      config.transport = TransportType.ServerSentEvents;
    } else {
      config.transport = TransportType.HTTP;
    }
  }

  return new PJSClient(config);
}
