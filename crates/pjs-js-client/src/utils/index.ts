/**
 * PJS Client Utilities
 * 
 * Helper functions for working with PJS protocol and client library.
 */

import {
  Frame,
  FrameType,
  JsonPath
} from '../types/index.js';
import { tokenizeJsonPath } from '../core/json-path.js';

/**
 * Validate a frame according to PJS protocol specification
 */
export function validateFrame(frame: any): frame is Frame {
  try {
    if (!frame || typeof frame !== 'object') {
      return false;
    }

    // Check required fields
    if (!frame.frame_type || !Object.values(FrameType).includes(frame.frame_type)) {
      return false;
    }

    if (typeof frame.priority !== 'number') {
      return false;
    }

    // Type-specific validation
    switch (frame.frame_type) {
      case FrameType.Skeleton:
        return frame.payload !== undefined;

      case FrameType.Patch:
        return Array.isArray(frame.payload?.patches) && frame.payload.patches.length > 0;

      case FrameType.Complete:
        return true; // Complete frames are minimal
        
      default:
        return false;
    }
  } catch {
    return false;
  }
}

/**
 * Parse and validate a JSON path.
 *
 * `segments` are the dot-separated pieces after `$`, with indices kept on their piece
 * (`$.users[0].name` gives `['users[0]', 'name']`).
 */
export function parseJsonPath(path: JsonPath): {
  segments: string[];
  isValid: boolean;
  errors: string[];
} {
  const parsed = tokenizeJsonPath(path);
  if (!parsed.ok) {
    return { segments: [], isValid: false, errors: [parsed.error] };
  }

  const segments: string[] = [];
  let lastIsPiece = false;
  for (const segment of parsed.segments) {
    if (segment.kind === 'key') {
      segments.push(segment.key);
      lastIsPiece = true;
    } else if (lastIsPiece) {
      segments[segments.length - 1] += `[${segment.index}]`;
    } else {
      segments.push(`[${segment.index}]`);
      lastIsPiece = true;
    }
  }
  return { segments, isValid: true, errors: [] };
}

/**
 * A thrown value as an `Error`; one that is not an `Error` becomes the `cause`,
 * so a `throw 'text'` in a callback is not lost.
 */
export function toError(thrown: unknown): Error {
  if (thrown instanceof Error) return thrown;
  const message = typeof thrown === 'string' ? thrown : 'A non-Error value was thrown';
  return new Error(message, { cause: thrown });
}

/**
 * Estimate the memory usage of a JavaScript object
 */
export function estimateObjectSize(obj: any): number {
  const seen = new WeakSet();
  
  function sizeOf(obj: any): number {
    if (obj === null || typeof obj !== 'object') {
      if (typeof obj === 'string') return obj.length * 2; // UTF-16
      if (typeof obj === 'number') return 8;
      if (typeof obj === 'boolean') return 4;
      return 0;
    }
    
    if (seen.has(obj)) return 0; // Circular reference
    seen.add(obj);
    
    let size = 0;
    
    if (Array.isArray(obj)) {
      size += obj.length * 8; // Array overhead
      for (const item of obj) {
        size += sizeOf(item);
      }
    } else {
      const keys = Object.keys(obj);
      size += keys.length * 8; // Object overhead
      
      for (const key of keys) {
        size += key.length * 2; // Key string
        size += sizeOf(obj[key]); // Value
      }
    }
    
    return size;
  }
  
  try {
    return sizeOf(obj);
  } catch {
    return 0;
  }
}

/**
 * Format bytes into human-readable string
 */
export function formatBytes(bytes: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let size = bytes;
  let unitIndex = 0;
  
  while (size >= 1024 && unitIndex < units.length - 1) {
    size /= 1024;
    unitIndex++;
  }
  
  return `${size.toFixed(1)} ${units[unitIndex]}`;
}

/**
 * Format duration into human-readable string
 */
export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  if (ms < 60000) return `${(ms / 1000).toFixed(1)}s`;
  if (ms < 3600000) return `${Math.floor(ms / 60000)}m ${Math.floor((ms % 60000) / 1000)}s`;
  
  const hours = Math.floor(ms / 3600000);
  const minutes = Math.floor((ms % 3600000) / 60000);
  return `${hours}h ${minutes}m`;
}
