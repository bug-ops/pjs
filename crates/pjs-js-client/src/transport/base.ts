/**
 * Base Transport - Abstract base class for PJS transport implementations
 * 
 * Defines the common interface for HTTP, WebSocket, and SSE transports.
 */

import { Emitter } from '../core/emitter.js';
import { Frame, JsonValue, PJSClientConfig, PJSError, PJSErrorType } from '../types/index.js';
import { parseMaxStreamBytes } from './limits.js';

/** Name of the SSE event (and NDJSON marker key) a server sends before closing on shutdown. */
export const SHUTDOWN_EVENT = 'shutdown';

/** Type guard for the server shutdown marker `{ "event": "shutdown" }`. */
export function isShutdownMarker(value: unknown): value is { event: typeof SHUTDOWN_EVENT } {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    return false;
  }
  const keys = Object.keys(value);
  return keys.length === 1 && keys[0] === 'event' && (value as { event: unknown }).event === SHUTDOWN_EVENT;
}

export interface ConnectResult {
  sessionId?: string;
  supportedFeatures?: string[];
}

export interface StreamOptions {
  sessionId: string;
  streamId: string;
  /** JSON document to stream (required by the WebSocket transport). */
  data?: JsonValue;
  queryParams?: Record<string, string>;
  headers?: Record<string, string>;
}

/** Events a transport emits, with the arguments of their listeners. */
export type TransportEvents = {
  frame: [frame: Frame];
  error: [error: PJSError];
  disconnect: [];
  [SHUTDOWN_EVENT]: [];
};

/**
 * Abstract base transport class
 */
export abstract class Transport extends Emitter<TransportEvents> {
  protected config: Required<PJSClientConfig>;
  protected isConnected = false;
  
  constructor(config: Required<PJSClientConfig>) {
    super();
    this.config = { ...config, maxStreamBytes: parseMaxStreamBytes(config.maxStreamBytes) };
  }

  /**
   * Connect to PJS server
   */
  abstract connect(): Promise<ConnectResult>;

  /**
   * Disconnect from server
   */
  abstract disconnect(): Promise<void>;

  /**
   * Start streaming from an endpoint
   */
  abstract startStream(endpoint: string, options: StreamOptions): Promise<void>;

  /**
   * Stop current stream
   */
  abstract stopStream(): Promise<void>;

  /**
   * Check if transport is connected
   */
  isTransportConnected(): boolean {
    return this.isConnected;
  }

  /**
   * Emit frame event (used by implementations)
   */
  protected emitFrame(frame: Frame): void {
    this.emit('frame', frame);
  }

  /**
   * Emit error event (used by implementations)
   */
  protected emitError(error: PJSError): void {
    this.emit('error', error);
  }

  /**
   * Emit disconnect event (used by implementations)
   */
  protected emitDisconnect(): void {
    this.emit('disconnect');
  }

  /**
   * Emit server shutdown event (used by implementations)
   */
  protected emitShutdown(): void {
    for (const call of this.pendingCalls(SHUTDOWN_EVENT, [])) {
      try {
        call();
      } catch (error) {
        // A throwing listener must not abort the shutdown flow for the others.
        this.reportListenerFailure(new PJSError(
          PJSErrorType.ServerShutdown,
          'Shutdown listener threw',
          undefined,
          error as Error
        ));
      }
    }
  }

  /** Reports a listener failure that must not unwind the transport: an `error` event when someone listens, else a debug log. */
  protected reportListenerFailure(error: PJSError): void {
    if (this.listenerCount('error') > 0) {
      this.emitError(error);
    } else if (this.config.debug) {
      console.error(`[PJS] ${error.message}:`, error.originalError);
    }
  }
}
