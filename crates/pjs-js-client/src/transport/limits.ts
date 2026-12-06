/**
 * Receiver-side limits shared by every transport (internal, not exported from
 * the package entry point).
 */

import { PJSError, PJSErrorType } from '../types/index.js';

/** UTF-8 byte length of a string without encoding it; a lone surrogate counts as U+FFFD (3 bytes), as in `TextEncoder`. */
export function utf8ByteLength(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const unit = text.charCodeAt(i);
    if (unit < 0x80) {
      bytes += 1;
    } else if (unit < 0x800) {
      bytes += 2;
    } else if (unit >= 0xd800 && unit < 0xdc00 && i + 1 < text.length && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      bytes += 4;
      i++;
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

/**
 * Cumulative byte counter for one stream, capped by `maxStreamBytes`.
 *
 * Each transport feeds it the bytes it receives: `StreamPatch` messages
 * (WebSocket), the NDJSON response body (HTTP) or `data` payloads (SSE).
 */
export class StreamByteBudget {
  private used = 0;

  constructor(private readonly limit: number) {}

  /** Adds `bytes` to the total; returns false once the total exceeds the limit. */
  consume(bytes: number): boolean {
    this.used += bytes;
    return this.used <= this.limit;
  }

  /** Message of the `ProtocolError` that reports an exceeded budget. */
  get overflowMessage(): string {
    return `Stream exceeded maxStreamBytes (${this.limit})`;
  }
}

/** Validates a configured `maxStreamBytes` and returns it; throws `ConfigurationError` when it is not a positive safe integer. */
export function parseMaxStreamBytes(value: number): number {
  if (!Number.isSafeInteger(value) || value <= 0) {
    throw new PJSError(
      PJSErrorType.ConfigurationError,
      `maxStreamBytes must be a positive safe integer, got ${String(value)}`
    );
  }
  return value;
}
