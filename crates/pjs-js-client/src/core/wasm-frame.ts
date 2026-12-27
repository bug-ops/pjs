/** Conversion of `pjs-wasm` frames, shared by `WasmBackend` and `WasmParser`. */

import { field } from '../transport/json-record.js';
import { Frame, FrameType, PatchOperation, PJSError, PJSErrorType } from '../types/index.js';
import type { FrameData } from 'pjs-wasm';

/** The frame types a `PriorityStream` delivers, by their wire name. */
function frameTypeOf(wasmType: string): FrameType.Skeleton | FrameType.Patch | FrameType.Complete {
  switch (wasmType.toLowerCase()) {
    case 'skeleton':
      return FrameType.Skeleton;
    case 'patch':
      return FrameType.Patch;
    case 'complete':
      return FrameType.Complete;
    default:
      throw new PJSError(PJSErrorType.ValidationError, `Unknown WASM frame type: ${wasmType}`);
  }
}

/**
 * Converts one `FrameData` to a client `Frame`, tagged with `metadata.source`.
 *
 * @throws PJSError `ValidationError` for an unknown frame type, `ParseError`
 * for a payload that is not JSON.
 */
export function convertWasmFrame(frameData: FrameData, source: 'wasm' | 'wasm-parser'): Frame {
  const frameType = frameTypeOf(frameData.type);

  let payload: unknown;
  try {
    payload = JSON.parse(frameData.payload);
  } catch (error) {
    throw new PJSError(
      PJSErrorType.ParseError,
      'Failed to parse WASM frame payload',
      { frameType: frameData.type, error: (error as Error).message }
    );
  }

  const base = {
    priority: frameData.priority,
    sequence: Number(frameData.sequence),
    metadata: { source }
  };
  switch (frameType) {
    case FrameType.Skeleton:
      return { ...base, frame_type: frameType, payload, complete: false };
    case FrameType.Patch: {
      // The operations are checked by `FrameProcessor.validateFrame` before they are applied.
      const patches = (field(payload, 'patches') ?? []) as PatchOperation[];
      return { ...base, frame_type: frameType, payload: { patches } };
    }
    case FrameType.Complete:
      return { ...base, frame_type: frameType };
  }
}
