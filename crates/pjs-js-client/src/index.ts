/**
 * PJS JavaScript/TypeScript Client Library
 * 
 * Priority JSON Streaming Protocol (PJS) client for JavaScript and TypeScript applications.
 * Provides progressive JSON loading with priority-based rendering for optimal user experience.
 * 
 * @example
 * ```typescript
 * import { PJSClient, Priority, TransportType } from '@pjson/node';
 * 
 * const client = new PJSClient({
 *   baseUrl: 'http://localhost:3000',
 *   transport: TransportType.HTTP
 * });
 * 
 * // Stream a document with progress callbacks; the endpoint argument is ignored
 * const data = await client.stream('/', {
 *   data: { users: [{ id: 1, name: 'Ada' }] },
 *   onRender: (partialData, metadata) => {
 *     if (metadata.priority >= Priority.High) {
 *       console.log(partialData);
 *     }
 *   },
 *   onProgress: (progress) => {
 *     console.log(`${progress.completionPercentage}% complete`);
 *   }
 * });
 * 
 * console.log('Complete data:', data);
 * ```
 * 
 * @license MIT OR Apache-2.0
 */

// Main client class
export { PJSClient, createPJSClient } from './core/client.js';

// Core processing classes
export { FrameProcessor } from './core/frame-processor.js';
export { JsonReconstructor } from './core/json-reconstructor.js';

// Transport implementations
export { Transport } from './transport/base.js';
export { HttpTransport } from './transport/http.js';
export type { HttpFailureContext } from './transport/http.js';
export { WebSocketTransport } from './transport/websocket.js';
export { SSETransport } from './transport/sse.js';
export { WasmBackend, createWasmBackend } from './transport/wasm-backend.js';
export type { WasmStreamOptions } from './transport/wasm-backend.js';

// Type definitions
export * from './types/index.js';

// Utility functions
export { validateFrame, parseJsonPath } from './utils/index.js';

// Parser module (optional WASM support)
export { WasmParser, createWasmParser } from './parser/index.js';
export type { WasmParserOptions, StreamingCallbacks } from './parser/index.js';

/**
 * Library version, taken from `package.json` at build time.
 */
export const VERSION: string = __PJS_VERSION__;

/**
 * Default client configuration
 */
export const DEFAULT_CONFIG = {
  timeout: 30000,
  debug: false,
  priorityThreshold: 10 // Priority.Background
} as const;

/**
 * Quick start function to create a PJS client with minimal configuration
 *
 * @param baseUrl - PJS server base URL
 * @param options - Additional client options
 * @returns Configured PJS client instance
 *
 * @example
 * ```typescript
 * import { quickStart } from '@pjson/node';
 *
 * const client = await quickStart('http://localhost:3000');
 * // `data` is the document to stream; the endpoint argument is ignored.
 * const result = await client.stream('/', { data: { users: [{ id: 1 }] } });
 * await client.disconnect();
 * ```
 */
export async function quickStart(
  baseUrl: string,
  options: Partial<import('./types/index.js').PJSClientConfig> = {}
): Promise<import('./core/client.js').PJSClient> {
  const { PJSClient } = await import('./core/client.js');
  return new PJSClient({
    baseUrl,
    ...DEFAULT_CONFIG,
    ...options
  });
}