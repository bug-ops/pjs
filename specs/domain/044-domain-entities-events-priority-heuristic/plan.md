---
aliases:
  - Domain Entities, Events and Priority Plan (as built)
tags:
  - sdd
  - plan
  - domain
  - entities
created: 2026-11-15
status: implemented
related:
  - "[[044-domain-entities-events-priority-heuristic/spec]]"
verified: 2026-11-18
---

# Plan 044: Domain Entities, Events and Priority Heuristic (as built)

Spec: [[044-domain-entities-events-priority-heuristic/spec|044]]. Index: [[MOC-specs]].

## Architecture

```mermaid
stateDiagram-v2
  [*] --> Preparing: Stream::new
  Preparing --> Streaming: start_streaming
  Preparing --> Failed: fail
  Preparing --> Cancelled: cancel
  Streaming --> Completed: complete
  Streaming --> Failed: fail
  Streaming --> Cancelled: cancel
  Completed --> [*]
  Failed --> [*]
  Cancelled --> [*]
```

```mermaid
flowchart LR
  DOC["SourceDocument (data and size estimates)"] --> SRC
  SRC["Stream.source_data (JsonData)"] -->|"services::skeleton, LeafKind placeholders"| SK["Skeleton frame (CRITICAL)"]
  SRC -->|collect_patches over objects| P["(FramePatch, Priority) list"]
  P -->|compute_priority + priority_rules overrides| CP["services::compute_priority"]
  P -->|"sort by priority desc then path asc, chunk_patches_for_commit(max_frames)"| CH["chunks"]
  CH -->|finalize_patch_frame| PF["Patch frames"]
  ST["Stream"] -->|create_completion_frame| CF["Complete frame"]
  SK --> REC["record_frame_created: sequence, stats"]
  PF --> REC
  CF --> REC
  WASM["pjs-wasm priority_assignment"] --> CP
```

Split of work inside `Stream`: `create_patch_frames` = `extract_prioritized_patches(&self)` (pure) + `commit_patch_frames(&mut self)`; the split lets `pjs-core` plan with `&` access and commit under `&mut`.

## Design decisions

- Entities hide fields and expose behaviour (`Frame` has no setters; `Stream` mutates via state-checked methods).
- `compute_priority` lives in a domain service module so server and WASM share one rule set; per-stream rules map to its `overrides`.
- Sequence numbers are assigned by the stream (`next_sequence`), not by callers, so frames from one stream are strictly increasing from 1.
- Chunking assigns a chunk the highest priority among its patches, trading precision for fewer frames.
- Events are a single tagged enum so the wire form is one JSON object with `event_type`; `event_type()` mirrors the tag for use without serialising.

## Public API surface

`pjson_rs_domain::{Frame, Stream, DomainEvent, SessionState, PriorityHeuristicConfig, ValueShape, compute_priority}`; modules `entities::{SourceDocument, frame::{Frame, FrameType, FrameBody, FramePatch}, stream::{Stream, StreamConfig, StreamState, StreamStats}, StreamMap}`, `events::*`, `services::*` (including `LeafKind`, the placeholder rule shared with `PriorityStreamer`). In `pjs-core`, `pjson_rs::DomainFrame` is the re-export of `Frame`.

## Contracts

| Function | Preconditions | Postconditions | Undefined / notes |
|---|---|---|---|
| `Stream::new(session, data, cfg)` | none | state `Preparing`, `next_sequence == 1`, fresh id | `source_data = Some(data)` |
| `Stream::start_streaming` | state `Preparing` | state `Streaming`, `updated_at` bumped | else `InvalidStateTransition`, state unchanged |
| `Stream::create_skeleton_frame` | `Streaming`, `source_data` is `Some` | frame seq == previous `next_sequence`; stats updated | else `InvalidStreamState` |
| `Stream::create_patch_frames(th, n)` | `Streaming`; `n: NonZeroUsize` | at most `n` frames, descending priority order of content, sequences consecutive | zero budget unrepresentable (#923) |
| `Stream::chunk_patches_for_commit(p, n)` | none | `ceil(len/n)`-sized chunks, `n: NonZeroUsize`; empty if `p` empty | static function |
| `Stream::complete` | `Streaming` | `Completed`, `completed_at` set | |
| `Stream::update_config` | active | config replaced | `InvalidStreamState` if finished |
| `Frame::patch` | non-empty patches | `Patch` frame whose payload survives the validating decoder | |
| `Frame` decode | wire JSON | `Err(InvalidFrame)` unless the type-specific rules hold | validates on decode (#752) |
| `DomainEvent::event_type` | none | equals the serde `event_type` tag | |
| `compute_priority(cfg, path, value)` | none | result in `1..=255`; override > field list > shape fallback | pure, total, no panics |
| `StreamMap::insert` | none | key == `stream.id()` | |

## Testing strategy

- `tests/frame_comprehensive.rs`, `tests/stream_comprehensive.rs`, `tests/events_comprehensive.rs`, unit tests in each module and in `services/priority.rs`.
- `tests/serde_golden.rs` pins `Frame`, `Stream`, `DomainEvent` wire forms.
- `pjs-wasm` tests (wasm32 only) exercise `compute_priority` through the JS-facing config builder.
- No fuzz target or benchmark targets the domain crate directly.

## Security notes

- No I/O, `unsafe` forbidden, errors are values.
- The domain only estimates retained memory (`SourceDocument`, `Stream::retained_bytes`); the limits belong to `pjs-core` ([[053-stream-session-aggregate/spec|053]], [[051-security-limits-and-validated-config/spec|051]]).
- The `Stream` walkers (`services::skeleton` and the patch walk) are bounded at `MAX_DESERIALIZE_DEPTH` (64): the skeleton nulls an object at that depth and the patch walk emits it whole as one `Set`.
