---
aliases:
  - Domain Entities, Events and Priority Heuristic
  - Frame and Stream Entities
  - compute_priority
tags:
  - sdd
  - spec
  - domain
  - entities
  - events
  - priority
created: 2026-11-15
status: implemented
priority: P2
code:
  - crates/pjs-domain/src/entities/frame.rs
  - crates/pjs-domain/src/entities/stream.rs
  - crates/pjs-domain/src/entities/stream_map.rs
  - crates/pjs-domain/src/events/mod.rs
  - crates/pjs-domain/src/services/priority.rs
  - crates/pjs-domain/src/services/patch_plan.rs
  - crates/pjs-domain/tests/frame_comprehensive.rs
  - crates/pjs-domain/tests/stream_comprehensive.rs
  - crates/pjs-domain/tests/events_comprehensive.rs
  - crates/pjs-domain/tests/patch_order_acceptance.rs
  - crates/pjs-wasm/src/priority_assignment.rs
related:
  - "[[042-domain-crate-contract-and-value-objects/spec]]"
  - "[[043-domain-schema-depth-guard-wire-encoding/spec]]"
  - "[[045-priority-stream-planning/spec]]"
  - "[[046-json-reconstruction/spec]]"
  - "[[070-wasm-bindings-api/spec]]"
verified: 2026-12-07
---

# Spec 044: Domain Entities, Events and Priority Heuristic

Part of [[MOC-specs]]. Rules in [[constitution]]. Plan: [[044-domain-entities-events-priority-heuristic/plan|plan]].

## Overview

**Problem.** Native HTTP delivery and the WebAssembly bindings must turn the same JSON payload into the same prioritised frames, and the session layer needs a typed record of what happened.

**Goal.** Specify the `Frame` and `Stream` entities (state machine, frame creation rules, statistics), `StreamMap`, the `DomainEvent` catalogue and event store trait, and `compute_priority`, the shared field-name/shape heuristic.

**Out of scope.** The `StreamSession` aggregate, ports and handlers (`pjs-core`); wire protocol text (`docs/architecture/SPECIFICATION.md`); stream planning in `pjs-core/src/stream` ([[045-priority-stream-planning/spec|045]]); client reconstruction ([[046-json-reconstruction/spec|046]]).

## User Stories

- As a server author, I create a stream from a JSON document, start it, and obtain a skeleton frame, priority-ordered patch frames and a completion frame.
- As a browser consumer (WASM), I get the same priorities as the server for the same path and value.
- As an operator, I subscribe to domain events and reconstruct session history.

## Functional Requirements

### FR-044-001 Frame types and constructors

`Frame` shall have private fields `stream_id`, `frame_type`, `priority`, `sequence: u64`, `timestamp: jiff::Timestamp` (UTC, set at construction), `body: Arc<FrameBody>` (shared between clones, so copying a frame never copies its payload, #1022), `metadata: HashMap<String, String>`. `frame_type()` is derived from the body. `FrameType` is `#[non_exhaustive]`: `Skeleton`, `Patch`, `Complete`, `Error`.
Constructors: `skeleton(stream_id, seq, data)` (priority `CRITICAL`); `patch(stream_id, seq, priority, Vec<FramePatch>) -> DomainResult` (error `InvalidFrame` if the list is empty; body `FrameBody::Patch`, whose wire payload is `{"patches":[{"path","operation":"set","value"}]}`); `complete(stream_id, seq, Option<checksum>)` (body `Complete { checksum }`, wire payload `{}` or `{"checksum": ..}`, `CRITICAL`); `error(stream_id, seq, message, Option<code>)` (body `Error { message, code }`, wire payload `{"message", ["code"]}`, `CRITICAL`).
Status: done.

### FR-044-002 Frame decoding

`Frame` deserialisation (through a private `FrameWire` and `TryFrom`) shall reject, with `DomainError::InvalidFrame`: a skeleton, complete or error frame whose priority is not critical; a patch payload that is not an object holding only a non-empty `patches` array of objects, each with exactly a valid `path`, `operation: "set"` and a `value`; a complete payload that is not an object with at most a string `checksum`; an error payload without a string `message`, with a non-string `code`, or with unknown keys. `Frame::validate()` and `Frame::payload()` were removed in #752; `Frame::body()` returns the typed `FrameBody` (`#[non_exhaustive]`: `Skeleton(JsonData)`, `Patch(Vec<FramePatch>)`, `Complete { checksum }`, `Error { message, code }`), whose `Serialize` is the wire payload.
A payload is decoded without the memory limit of [[042-domain-crate-contract-and-value-objects/spec|042]] FR-042-009 and with a nesting limit of 67: patches repeat their paths, so a frame can take more memory than the document it was built from, and every frame built from a document of at most 64 levels shall decode again from JSON and MessagePack. A consumer reading frames from an untrusted source bounds the input length.
Status: done.

### FR-044-003 Frame accessors

`Frame` shall expose getters, `with_metadata(key, value)` (builder), `metadata()`, `metadata_value()`, `is_critical()`, `is_high_priority()`, and `estimated_size()` (compact JSON length of the body, counted without building the string, + metadata + 200).
`FramePatch` is a set-patch with private `path: JsonPath` and `value: JsonData`: constructor `set`, getters `path()` and `value()`; it has no standalone serde. `PatchOperation`, `append`, `merge` and `delete` were removed in #752 (the domain only emits `set`).
Status: done.

### FR-044-004 Stream state machine

`Stream` shall hold `id` (fresh `StreamId`), `session_id`, `state`, `config`, `stats`, timestamps (`created_at`, `updated_at`, `completed_at`: `jiff::Timestamp`; `duration()` is `Option<jiff::SignedDuration>`), `next_sequence` (starts at 1), `source_data` (`Option`, shared between clones, released by every terminal transition; decoding a finished stream that still carries it fails), the estimates of its `SourceDocument`, `metadata`. `StreamState` (`#[non_exhaustive]`): `Preparing`, `Streaming`, `Completed`, `Cancelled`. A stream cannot fail (#1025).
Transitions: `start_streaming` (Preparing -> Streaming); `complete` (Streaming -> Completed); `cancel` (Preparing or Streaming -> Cancelled). Any other source state shall return `DomainError::InvalidStateTransition`. `Completed`/`Cancelled` set `completed_at`. A private `Lifecycle` enum owns `completed_at`, so it is `Some` exactly in a terminal state (#753). Deserialisation validates that the state, `completed_at` and `next_sequence >= 1` agree. Predicates: `is_active` (Preparing or Streaming), `is_finished`.
`SourceDocument::from(JsonData)` shall traverse the data once and record upper estimates of the memory of the data and of the stored frames of one delivery (twice the data, the path of every patch and at most `MAX_CHARGED_PATCH_FRAMES` = 1 000 patch frames); `retained_bytes()` is their sum plus `STREAM_OVERHEAD_BYTES`. The same walk records `encoded_patch_overhead()`, the bytes of JSON that the patches of one delivery take besides their values. The walk that measures the data does not enter arrays and objects nested deeper than `MAX_DESERIALIZE_DEPTH`; for such data `check_depth()` returns `InvalidInput` and `retained_bytes()` is `usize::MAX` (#1052, spec 053). `Stream::retained_bytes()` shall return `STREAM_OVERHEAD_BYTES` (8 KiB) plus both estimates while unfinished, plus `frame_bytes` when completed, and the overhead alone when failed or cancelled; a finished stream restored by deserialization has no data and is charged the overhead only.
Status: done.

### FR-044-005 Frame generation rules

While not `Streaming`, `create_skeleton_frame`, `create_patch_frames`, `extract_prioritized_patches`, `commit_patch_frames`, `finalize_patch_frame` and `create_completion_frame` shall return `InvalidStreamState`. In `Streaming`:
- the skeleton is `services::skeleton(data, MAX_DESERIALIZE_DEPTH)`, the one transform shared with `pjs-wasm` (#758), whose leaf placeholders are `services::LeafKind::placeholder`, shared with `PriorityStreamer` (#924): strings become `null`, integers 0, floats `0.0`, booleans `false`, arrays `[]`; it recurses into every object key like any other (no value is kept verbatim by key), turns an object at depth 64 or deeper into `null`, and yields `null` for a scalar root and `[]` for an array root;
- patch extraction walks objects only and addresses every key (`.`, `[`, `]` and the empty key included) through a `JsonPath` with quoted segments; every non-object value (scalars, `LargeUnsigned`, whole arrays) and every empty object becomes a `Set` patch at its `JsonPath` (#862), kept when its priority is `>= threshold`; an object at depth 64 (`MAX_DESERIALIZE_DEPTH`) is emitted whole as one `Set`, so the walk is bounded and the skeleton's `null` cutoff stays lossless; no other subtree is skipped and no root `Set` is emitted for an object root; dropped leaves and arrays stay absent;
- array elements are never descended into: an array travels whole in one `Set`; patch frames assume that the skeleton (or a parent-creating client) provides the parent objects;
- one `PriorityHeuristicConfig` is built per extraction and the path is walked as one mutable buffer; a leaf is priced on the borrowed buffer and its path and value are cloned only when its patch is emitted (#755, #756);
- extracted patches are sorted by descending priority, then by path ascending (FR-044-027);
- `create_patch_frames`, `commit_patch_frames` (`Stream` and `StreamMut`) and `chunk_patches_for_commit` take `max_frames: NonZeroUsize`, so a zero budget is unrepresentable and cannot silently drop every patch (#923);
- `chunk_patches_for_commit(patches, max_frames)` splits them into `ceil(n / max_frames)`-sized chunks (empty for no patches), each chunk's priority being its maximum; the patches are moved into the chunks, not cloned;
- each created frame takes `next_sequence`, then `next_sequence += 1`.
Status: done.

### FR-044-006 Stream statistics and progress

Each created frame shall update `StreamStats` (`total_frames`, per-type counters, `total_bytes` from `estimated_size`, `critical_bytes`, `high_priority_bytes`, `average_frame_size`). `progress()` shall be 0.0 (Preparing), 1.0 (Completed), a heuristic `min(total_frames / 100, 0.9)` (Streaming; 0.1 before the first frame) or `min(total_frames / 100, 0.99)` (Cancelled).
Status: done (heuristic by design).

### FR-044-007 Stream configuration

`StreamConfig` shall hold only `priority_rules: HashMap<String, Priority>` (serialised as `u8` values); the inert `max_frame_size`, `max_frames_per_batch` and `enable_compression` fields were removed (#760). `update_config` shall succeed only while the stream is active.
`priority_rules`, when non-empty, become `overrides` of the heuristic in FR-044-011.
`Stream::with_clock(session_id, data, config, Arc<dyn clock::TimeProvider>)` shall take `created_at`, `updated_at`, `completed_at` and the timestamps of the frames the stream builds from the injected clock; `Stream::new` and a deserialised stream use the system clock. `TimeProvider` and `SystemTimeProvider` live in `pjson_rs_domain::clock` and are re-exported by `pjs-core` ports (#759).
Status: done.

### FR-044-008 `StreamMap`

`StreamMap` shall index streams by their own id (`insert`, `get`, `get_mut`, `len`, `is_empty`, `iter`, `values`, `drain`). `get_mut` returns a `StreamMut` guard that exposes only the state-transition and config methods (`start_streaming`, `cancel`, `update_config` and the frame commits) so a stream's identity cannot be changed through the map (#573); its wire format and decode checks are in [[043-domain-schema-depth-guard-wire-encoding/spec|043]] FR-043-009.
Status: done.

### FR-044-009 Domain events

`DomainEvent` shall be a `#[non_exhaustive]` enum serialised with an `event_type` tag in `snake_case` and timestamped (`jiff::Timestamp`, serialised as RFC 3339 UTC with a `Z` suffix and the shortest exact fraction; `metadata()["timestamp"]` uses the same form), with these 9 variants (`SessionTimedOut`, `SessionTimeoutExtended` and `StreamFailed` had no producer and were removed, #987 and #1025; the 9 never-constructed variants `SessionExpired`, `SkeletonGenerated`, `PatchFramesGenerated`, `PriorityThresholdAdjusted`, `PerformanceMetricsRecorded`, `BackpressureReceived`, `StreamPaused`, `StreamResumed` and `CreditsUpdated` were removed in #808):
- session: `SessionActivated`, `SessionClosed`;
- stream lifecycle: `StreamCreated`, `StreamStarted`, `StreamCompleted`, `StreamCancelled`, `StreamConfigUpdated`, `StreamEvicted { session_id, stream_id, timestamp }` (#861);
- generation: `FramesBatched { frame_count }`.
There is no timeout event: eviction of an ended session publishes no events ([[055-application-commands/spec|055]] FR-014). `StreamCancelled` is emitted when a stream is cancelled, including by a session close (see [[053-stream-session-aggregate/spec|053]]).
Accessors: `session_id()`, `stream_id() -> Option`, `timestamp()`, `occurred_at()` (alias), `kind() -> DomainEventKind`, `event_type() -> &'static str` (equal to `kind().as_str()` and to the serde tag), `is_completion()` (`StreamCompleted`, `SessionClosed`), `metadata() -> HashMap<String,String>`.
Status: done.

### FR-044-010 Session state, event store, subscriber

`SessionState` shall be `Initializing | Active | Closing | Completed | Expired` (`as_str`; `Failed` had no producer and was removed, #1034). The `EventStore` trait shall provide `append_events`, `get_events_for_session`, `get_events_for_stream`, `get_events_since` (all `Result<_, String>`); `InMemoryEventStore` implements it for tests. `EventId` wraps a UUID. `EventSubscriber` declares `fn handle(&self, event: &DomainEvent) -> impl Future<Output = DomainResult<()>> + Send;` (return-position `impl Trait` in traits, #806). `PriorityDistribution` (with `total_frames`, `as_percentages`, `from_counts`) and `PriorityPercentages` are standalone statistics types; the `events::PerformanceMetrics` payload was removed with its event (#808).
Status: done. These items have no users outside `pjs-domain` (see Open Questions); `pjs-core` defines its own port (`EventPublisherGat`).

### FR-044-012 Event kinds

`DomainEventKind` shall be a `Copy` enum with one unit variant per `DomainEvent` variant and `as_str() -> &'static str` returning the serde `event_type` tag. `DomainEvent::kind()` is total: for every variant `serde_json::to_value(&e)["event_type"] == e.kind().as_str()` (property test). `InMemoryEventPublisher::events_by_type(kind)` and `StoredEvent.kind` use it instead of strings (#808).
Status: done.

### FR-044-011 Priority heuristic

`compute_priority(&PriorityHeuristicConfig, &JsonPath, ValueShape) -> Priority` shall apply, in order (`ValueShape` is `String { len } | Array { len } | Object { len } | Scalar`, built with `ValueShape::from(&JsonData)`; the function allocates nothing, #755):
1. exact, case-sensitive match of the path's last key in `overrides` (only when the last segment is a key);
2. case-insensitive match of that key against the lists, first match wins in order critical, high, medium, low, background. Defaults: critical `id uuid status state error type kind`; high `name title label email username description message`; medium `content body value data`; low `created_at updated_at version metadata`; background `analytics debug trace logs history comments reviews`;
3. otherwise start at `MEDIUM` (50): depth 0 or 1 adds 20, depth 2 adds 10, depth > 5 subtracts 10; then a value adjustment: string longer than 1000 subtracts 20, shorter than 50 adds 5; array longer than 100 subtracts 40, longer than 10 subtracts 15; object with more than 10 keys subtracts 10. Arithmetic saturates within 1..=255.
`PriorityHeuristicConfig` has public fields for the lists, thresholds (`large_array_threshold` 100, `mid_array_threshold` 10, `large_string_threshold` 1000, `small_string_threshold` 50, `large_object_threshold` 10) and `overrides`, plus `add_*_field` and `add_override` helpers.
The function is shared by `Stream` and `pjs-wasm` (`priority_assignment.rs`), so server and browser agree.
Status: done.

### FR-044-013 Frame plan

WHEN `Stream::plan_frames(&self, threshold)` is called on a `Streaming` stream THE SYSTEM SHALL return a `FramePlan` (stream id, skeleton, prioritized patches) without mutating the stream. The planned skeleton holds only the paths that have a patch: a value withheld by the threshold is absent (not a placeholder), an object whose every value is withheld is absent, an array is present or absent as a whole, and a withheld root object becomes `{}`, a withheld root array or scalar `null`. `Stream::commit_frame_plan(plan, max_frames: NonZeroUsize)` requires `Streaming` and `plan.stream_id == self.id` (else `InvariantViolation`), returns `[Skeleton, Patch x k, Complete]` with `k <= max_frames` (0 when there are no patches) and contiguous sequences, and leaves the stream `Completed`. `create_skeleton_frame` and the patch-only building blocks of FR-044-005 take no part in the withholding rule.
Status: done (#829).

### FR-044-014 Root member priority

`compute_root_member_priority(config, key, shape)` shall equal `compute_priority` for the path `$.<key>` without building a path.
Status: done (#875).

### FR-044-025 Shared patch planner

`services::plan_patches(data, threshold, heuristic, max_depth) -> PatchPlan` is the only patch walk and skeleton pruning; `Stream::plan_frames`/`extract_patches` and pjs-wasm `generateFrames` use it. Every delivered value appears exactly once (leaves, whole arrays, empty objects), the skeleton holds no withheld path, and `max_depth` is capped at `MAX_DESERIALIZE_DEPTH` (#885, #886). The default heuristic ranks a root member with one table lookup, exposed as `services::priority::compute_default_root_member_priority` (#878).

The exact coverage and withholding rules are FR-044-026; patch order and frame chunking are FR-044-027.

### FR-044-026 Plan coverage and withholding

Definitions, for a document `d`, `max_depth` and threshold `thr`: `md = min(max_depth, 64)`. A path `q` is a **frontier path** of `d` iff it resolves in `d`, every strict prefix of `q` addresses a non-empty object at depth `< md`, and the node at `q` is not a non-empty object or `|q| >= md`.

WHEN `plan_patches(d, thr, heuristic, max_depth)` returns THE SYSTEM SHALL guarantee:

- **coverage**: `(q, v, p)` is a patch iff `q` is a frontier path, `v` is the value of `d` at `q`, `p` is the priority of `q`, and `thr <= p`;
- **no duplicates**: patch paths are pairwise distinct;
- **withheld**: `withheld` is true iff some frontier path has a priority below `thr`;
- **admits**: every patch path resolves in the plan skeleton.

**Priority**: must
**Formal**: invariant
**Formal target**: L2

The exact full and pruned skeletons are checked at L0 only (differential testing).
Status: done (behaviour). L0 model in `formal/Pjs/Model/Plan.lean` compared with Rust by `crates/pjs-formal-tests/tests/oracle_diff.rs`; L1 statements in `formal/Pjs/Spec/Plan.lean` approved by the user on 2026-12-14; proved (L2) in `formal/Pjs/Proofs/`, no `sorry`.

### FR-044-027 Deterministic patch order and frame chunking

WHEN a patch plan is produced THE SYSTEM SHALL order the patches strictly by priority descending, then by path ascending. Path segments are totally ordered (`Index < Key`, indices numerically, keys by their UTF-8 bytes); paths compare lexicographically and a proper prefix sorts first.

WHEN patches are chunked into at most `m >= 1` frames THE SYSTEM SHALL guarantee that the concatenation of the chunks equals the patches, there are at most `m` chunks, every chunk is non-empty, and, for input ordered as above, chunk priorities are non-increasing.

Non-increasing priority is claimed for patch frames only: the skeleton frame is first by position (priority `CRITICAL`) and a patch frame may outrank it through `priority_rules` overrides.

**Priority**: must
**Formal**: invariant
**Formal target**: L2

Frame layout (skeleton first, completion last), sequence numbers and chunk priority = maximum of its patches are checked at L0 only.
Status: done (behaviour, #920). L0 model in `formal/Pjs/Model/Order.lean` and `Plan.lean` compared with Rust by `crates/pjs-formal-tests/tests/oracle_diff.rs`; L1 statements in `formal/Pjs/Spec/Order.lean` approved by the user on 2026-12-14; proved (L2) in `formal/Pjs/Proofs/`, no `sorry`. `plan_patches` walks object members in key byte order and sorts stably by priority. The sort compares an inline 16-byte key prefix; each run of keys that tie on it is prefixed again after the bytes the whole run shares. That shared length is computed once per run, so a single key that diverges soon after byte 16 removes the gain for its run (#930).

## Non-Functional Requirements

- NFR-TYPE-044-001: state transitions return typed errors instead of panicking; frame constructors enforce the non-empty patch rule.
- NFR-PERF-044-001: default priority computation resolves a key with one lookup in the `DEFAULT_FIELDS` table; frame creation clones patches.
- NFR-COMPAT-044-001: wire shapes of `Frame`, `Stream` and `DomainEvent` are pinned by `tests/serde_golden.rs`; event tags are snake_case and an unknown tag fails deserialisation.

## Data Model

`Frame`, `FrameType`, `FrameBody`, `FramePatch`, `Stream`, `StreamState`, `StreamConfig`, `StreamStats`, `StreamMap`, `DomainEvent`, `DomainEventKind`, `SessionState`, `PriorityDistribution`, `PriorityPercentages`, `EventStore`, `InMemoryEventStore`, `EventId`, `EventSubscriber`, `PriorityHeuristicConfig`, `ValueShape`, `FrameBody`, `compute_priority`.

## Edge Cases and Errors

| Case | Result |
|---|---|
| `Frame::patch` with no patches | `InvalidFrame` |
| `start_streaming` twice | `InvalidStateTransition` |
| `complete` while `Preparing` | `InvalidStateTransition` |
| `fail`/`cancel` after `Completed` | `InvalidStateTransition` |
| frame creation while `Preparing` | `InvalidStreamState` |
| skeleton or frame plan on a finished stream | `InvalidStreamState` (`source_data` is released on the terminal transition) |
| `chunk_patches_for_commit(.., 0)` | not representable: `max_frames` is `NonZeroUsize` (#923) |
| object key `"a.b"` | addressed by a quoted path segment and patched like any other key |
| `max_depth = 0`, object root withheld by the threshold | plan skeleton is `null`, not `{}` |
| unknown `event_type` on decode | serde error |

## Success Criteria

- `cargo nextest run -p pjson-rs-domain` passes the frame, stream, events and golden suites.
- `cargo test -p pjson-rs-domain --doc` passes the `compute_priority` examples (`$.user.id` critical; `$.nickname` short string = 75).

## Agent Boundaries

- Always: add new frame or event kinds as new enum variants with golden-test coverage; keep `compute_priority` the single source of priority logic (WASM and HTTP).
- Ask first: changing default field lists or thresholds (visible to every consumer); relaxing the `Frame` and `Stream` decode validation.
- Never: read `Timestamp::now()` inside `Stream`; its time comes from the injected `clock::TimeProvider` (`Stream::with_clock`, #759).

## Open Questions

- The standalone constructors `Frame::skeleton`/`patch`/`complete`/`error` still read `Timestamp::now()`; only frames built by `Stream` take the stream clock.
- Patches treat whole arrays as leaf values, so array elements are never prioritised individually; the domain patch model is set-only (#751 narrowed to this; a domain-owned op type with a payload per op remains open).
- `DomainEvent` deserialises without invariant checks (`Frame` and `Stream` validate since #752 and #753).
- `FramesBatched` carries its count as `usize` (platform-width on the wire); a fixed-width integer would be stricter.
- `EventStore` returns `Result<_, String>` (stringly typed errors); `EventStore`, `InMemoryEventStore`, `EventId`, `EventSubscriber` are unused outside the domain crate.
- `Stream::progress` is a frame-count heuristic, not a measure of delivered data.
- `PriorityPercentages::default` is hand-written equivalent to a derive.
- Lists in `PriorityHeuristicConfig` are `Vec<String>`; a field can appear in several tiers and the first tier wins silently.

## See Also

- [[044-domain-entities-events-priority-heuristic/plan|Plan (as built)]]
- [[082-protocol-core-formal-model/spec|082 Protocol core formal model]]
- [[042-domain-crate-contract-and-value-objects/spec|042 Value objects]]
- [[043-domain-schema-depth-guard-wire-encoding/spec|043 Schema, depth guard, wire encoding]]
- [[045-priority-stream-planning/spec|045 Priority stream planning]], [[046-json-reconstruction/spec|046 JSON reconstruction]], [[070-wasm-bindings-api/spec|070 WASM bindings]]
- `docs/architecture/SPECIFICATION.md`
