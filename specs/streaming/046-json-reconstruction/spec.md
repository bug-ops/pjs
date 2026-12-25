---
aliases:
  - JSON Reconstruction
  - JsonReconstructor
tags:
  - sdd
  - spec
  - stream
  - client
created: 2026-11-15
status: implemented
related:
  - "[[045-priority-stream-planning/spec]]"
  - "[[031-array-duplication-reconstruction/spec]]"
code:
  - crates/pjs-core/src/stream/reconstruction.rs
verified: 2026-11-18
---

# Spec 046: JSON Reconstruction

[[constitution]] | [[MOC-specs]]

## Overview

**Problem.** A receiver of `PriorityStreamFrame`s must rebuild the full JSON progressively and know when it is complete.

**Goal (as built).** `JsonReconstructor` is a synchronous, in-memory state machine: queue frames, apply them in order, expose the current partial document, statistics and a rough progress estimate.

**Out of scope.** Network I/O, ordering/reordering of out-of-order frames (frames are applied strictly in queue order), checksum verification, TypeScript client (see [[020-ts-client-wasm-api-sync/spec|spec 020]]; its patch differences from this applier are listed in [[073-js-client-core/spec|spec 073]] FR-009).

## User Stories

- As a client, I add frames as they arrive and call `process_all_frames` to update the visible document.
- As a UI, I read `current_state()` and `progress()` to render partial data.
- As a tester, I replay a whole `StreamingPlan` and assert equality with the original ([[045-priority-stream-planning/spec|spec 045]]).

## Functional Requirements

Requirement ids were renumbered on 2026-12-14 to be unique across specs. Archived deltas under `changes/archive/` keep the historical ids.

| Old | New | Old | New | Old | New |
|---|---|---|---|---|---|
| FR-001 | FR-046-001 | FR-004 | FR-046-004 | FR-007 | FR-046-007 |
| FR-002 | FR-046-002 | FR-005 | FR-046-005 | FR-008 | FR-046-008 |
| FR-003 | FR-046-003 | FR-006 | FR-046-006 | FR-009 | FR-046-009 |

### FR-046-001 Frame queue
`add_frame` shall enqueue a frame and start the timing on the first call. `process_next_frame` pops one frame (returns `ProcessResult::NoFrames` when empty); `process_all_frames` drains the queue and returns one `ProcessResult` per frame, stopping at the first error.
Status: done. On a patch error the failing frame has already been popped and counted in `frames_processed`; remaining frames stay queued. A frame rejected after `Complete` (FR-046-007) is popped but not counted.
Code: `add_frame`, `process_next_frame`, `process_all_frames`.

### FR-046-002 Skeleton application
A `Skeleton` frame shall replace the entire current state with its `data` (its `priority` and `complete` fields are ignored).
Status: done.

### FR-046-003 Patch application
For a `Patch` frame, each patch (`JsonPatch.patch`, a `WirePatch`) shall be applied in order through the crate-private `stream::patch::apply_patch`, shared with the WebSocket client (#751): `Set` -> `json_tree::set`; `Merge`, `Append` and `AppendStr` resolve the target with `resolve_mut` and extend the object, array or string (a wrong target kind fails with `ExpectedObject`/`ExpectedArray`/`ExpectedString`). There is no path depth limit; the WebSocket client checks `MAX_PATCH_PATH_DEPTH` before it calls the shared core. A failing patch leaves the state unchanged; patches applied earlier in the same frame stay applied. The result is `PatchesApplied { priority, paths }`; the patch count is `paths.len()`.
Status: done. A failing patch aborts the frame; patches before it stay applied (no rollback).

### FR-046-004 Set semantics
`apply_patch` with `WirePatch::Set` (over `json_tree::set`) on the root path replaces the whole document. Otherwise it navigates to the parent (all segments but the last) and matches on the last segment: a key on an object parent inserts or overwrites the entry; an index on an array parent overwrites an existing element and fails with `IndexOutOfBounds` for `index >= len`; a segment kind that does not match the node fails with `ExpectedObject` (key segment) or `ExpectedArray` (index segment). A missing step on the way fails with `KeyNotFound` or `IndexOutOfBounds`. The state is unchanged on error.

WHEN a `Set` is applied to any state, path and value THE SYSTEM SHALL produce the state, or the error kind and payload, given by the rules above; the Lean model of `Set` is their executable form.

**Priority**: must
**Formal**: algorithm
**Formal target**: L0

The harness reaches this code through `JsonReconstructor`, the Rust reference applier (`apply_patch` and `json_tree` are crate-private). The TypeScript client runs the shared cases of `crates/pjs-core/tests/fixtures/patch_conformance.jsonl`; its accepted differences are in [[073-js-client-core/spec|spec 073]] FR-009 (#925).
Status: done (behaviour and L0, its target): the model in `formal/Pjs/Model/Patch.lean` is compared with `JsonReconstructor` by `crates/pjs-formal-tests/tests/oracle_diff.rs`.

### FR-046-005 Append semantics
`apply_patch` with `WirePatch::Append` shall resolve the target with `json_tree::resolve_mut` and extend the array with the values. A target that is not an array fails with `ExpectedArray`; a path that does not resolve fails as in FR-046-004. The state is unchanged on error.
Status: done.

### FR-046-006 Remove semantics (removed)
Removed in #751: `PatchOperation::Remove`, `remove_at_path`, `json_tree::remove` and `PatchError::NoTargetKey` no longer exist. The producers (`PriorityStreamer`, the domain `Stream`) only emit `set` and `append`.
Status: done.

### FR-046-007 Completion
A `Complete` frame shall set `is_complete()` to true and finish the timing; the checksum is ignored. Every frame processed afterwards (`Skeleton`, `Patch` or a second `Complete`) is rejected with `Error::FrameSequence(FrameSequenceError::AfterComplete)`: the frame is consumed and dropped, state and stats stay unchanged, frames queued behind it stay queued and are rejected the same way, and `process_all_frames` returns at the first rejection. `reset()` accepts a new stream.
Status: done (#761).

### FR-046-008 Progress and statistics
`progress()` returns `1.0` when complete, `0.0` before any frame, otherwise `processed / (processed + queued)` capped at `0.95`. `ReconstructionStats` is a read-only view: `u64` counters (saturating) exposed through getters `frames_processed`, `patches_applied`, `skeleton_frames`, `patch_frames`, plus `duration`, `frames_per_second` and `patches_per_second`, which are `None` until `Complete` has been processed. Timing is a private enum (`NotStarted`, `Running`, `Finished`), so an end without a start cannot exist; `JsonReconstructor::duration` delegates to `ReconstructionStats::duration`. `reset()` restores the initial state.
Status: done.

### FR-046-009 Error type
All failures shall be `crate::Error::Patch(PatchError)` with variants `KeyNotFound(String)`, `IndexOutOfBounds { index, len }`, `ExpectedObject`, `ExpectedArray`, `ExpectedString`, `PathTooDeep` (`NoTargetKey` was removed in #751 with `Remove`, `NotAnIndex` and `NotAContainer` in #719 as unreachable; `UnsupportedSegment` was removed in #699: `PathSegment` is closed).
Status: done (stringly typed; see Open Questions).

## Non-Functional Requirements

- NFR-CORR-001: replaying any plan produced by `PriorityStreamer::analyze` in order yields the source value (tests in `stream/priority.rs`).
- NFR-ROB-001: patches for missing parents must return `Err`, never panic (`test_error_invalid_parent`, `test_error_array_index_out_of_bounds`).
- NFR-SEC-001: no limits on frame count, queue length, patch count, document size or path depth. `[NEEDS CLARIFICATION: untrusted input needs external bounds]`.

## Data Model

`JsonReconstructor { current_state: serde_json::Value, frame_queue: VecDeque<PriorityStreamFrame>, stats: ReconstructionStats }` (`is_complete()` is derived from the stats' `Timing::Finished`, there is no separate flag); `ProcessResult { NoFrames, SkeletonApplied, PatchesApplied{priority, paths}, ReconstructionComplete }` (distinct from `stream::ProcessResult` of `StreamProcessor`, same name); `ReconstructionStats` with private `u64` counters and a private `Timing` enum.

## Edge Cases and Errors

| Case | Result |
|---|---|
| `process_next_frame` on empty queue | `Ok(NoFrames)` |
| Patch path with missing intermediate key | `Err("Key not found: ..")` |
| `Set` on array parent, index == len | `Err("Array index out of bounds")` |
| Path ending in an index segment | resolved (#719): `Set` on `$.arr[i]` acts on element `i`; `Set` on `$.a[0]` where `a` is not an array fails with `ExpectedArray` |
| Frames after `Complete` | `Err(FrameSequence(AfterComplete))`; frame dropped, state and stats unchanged |

## Success Criteria

- 20 unit tests in `stream/reconstruction.rs` pass; round-trip tests in `stream/priority.rs` pass.

## Agent Boundaries

- Always: keep application strictly ordered; add a test for each new path shape.
- Ask first: adding out-of-order buffering, rollback, or changing the `PatchError` variants (removal of `NotAnIndex`/`NotAContainer` approved by the user in #719).
- Never: panic on malformed patches; silently swallow errors that lose data.

## Open Questions

1. Resolved (#761): counters are `u64` with saturating increments. The frame queue is still unbounded; callers bound it (see NFR-SEC-001).
2. Resolved by #599: errors are typed `PatchError` variants.
3. `Skeleton.complete` is ignored, so "skeleton may continue in later frames" has no effect.
4. Resolved (#751): `Replace` and `Remove` no longer exist; the reconstructor applies the `WirePatch` ops.
5. `Instant` times make `ReconstructionStats` non-`Serialize`; fine for local use only.

## See Also

- [[046-json-reconstruction/plan|plan]], [[045-priority-stream-planning/spec|spec 045]], [[031-array-duplication-reconstruction/spec|spec 031]], [[082-protocol-core-formal-model/spec|spec 082]]
- `crates/pjs-demo/src/clients/websocket_demo.rs` (demo-local reconstructor type)
