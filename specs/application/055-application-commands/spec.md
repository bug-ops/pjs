---
aliases:
  - Application Commands
  - CQRS write side
tags:
  - sdd
  - spec
  - application
  - cqrs
  - commands
created: 2026-11-15
status: implemented
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[052-domain-gat-ports/spec|Domain GAT ports]]"
  - "[[053-stream-session-aggregate/spec|StreamSession aggregate]]"
  - "[[056-application-queries-dto/spec|Queries and DTOs]]"
  - "[[017-axum-error-http-status-mapping/spec|ApplicationError to HTTP (017)]]"
  - "[[011-zstd-dictionary-compression/spec|zstd dictionary (011)]]"
code:
  - crates/pjs-core/src/application/mod.rs
  - crates/pjs-core/src/application/commands/mod.rs
  - crates/pjs-core/src/application/handlers/mod.rs
  - crates/pjs-core/src/application/handlers/command_handlers.rs
  - crates/pjs-core/src/application/shared.rs
verified: 2026-12-07
---

# Spec 055: Application Commands and Command Handlers

> [!info] Verification (2026-11-15)
> **State: implemented.** Six commands are handled by `SessionCommandHandler<R, P, F>`. Mutations go through atomic repository methods; frame generation is store-then-commit (#889).

## 1. Overview

### Problem
Write operations on sessions and streams need one orchestration layer that validates input, applies domain changes atomically, publishes domain events, and persists produced frames.

### Goal
Document commands, `CommandHandlerGat`, `SessionCommandHandler`, `CommandValidator`, `ApplicationError` and the ordering guarantees between persistence, event publishing and frame storage.

### Out of scope
- HTTP routing and status mapping ([[017-axum-error-http-status-mapping/spec|017]]).
- Read side ([[056-application-queries-dto/spec|056]]).
- WebSocket frame production, which uses a separate session model.

## 2. User Stories
- As an HTTP adapter, I send a typed command and receive an id, a frame list or `()`.
- As an operator, I get a `Validation` error before any state changes when input is out of limits.
- As a client polling frames, I read previously generated frames from the frame store.

## 3. Functional Requirements

### FR-001 Commands are plain serde DTOs
The crate shall define `CreateSessionCommand { config: SessionConfig, client: ClientInfo, owner: Principal }`, `CreateStreamCommand { session_id, source_data: JsonData, config: Option<StreamConfig> }`, `StartStreamCommand`, `GenerateFramesCommand { session_id, stream_id, priority_threshold: PriorityDto, max_frames }`, `CloseSessionCommand`, `CancelStreamCommand { session_id, stream_id }`. Ids are `SessionIdDto`/`StreamIdDto`, priority is `PriorityDto`.
Code: `application/commands/mod.rs`.

### FR-002 GAT handler traits
`CommandHandlerGat<TCommand>` shall declare `type Response` and `fn handle(&self, command: TCommand) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;` (return-position `impl Trait` in traits, stable, #806; implementors write `async fn handle`). `SessionCommandHandler<R, P, F>` shall implement it for all six commands, with `R: StreamRepositoryGat`, `P: EventPublisherGat`, `F: FrameStoreGat`. Responses: `SessionId`, `StreamId`, `()`, `Vec<Frame>`.
Code: `application/handlers/mod.rs`, `command_handlers.rs`.

### FR-003 Construction
`SessionCommandHandler::new(repository, event_publisher, dictionary_store, frame_store)` is the only constructor; there is no default type parameter, so the application layer names no infrastructure type (#844).

### FR-004 CreateSession
When `CreateSessionCommand` is handled, the handler shall validate it (FR-009), build the session with the command's `owner`, set the command's `client` on it, call `activate()`, `save_session` and `publish_batch` of the drained events, and return the new `SessionId`. WHEN `save_session` fails with `ResourceExhausted` THE SYSTEM SHALL evict ended sessions with zero grace (FR-014) and save once more. The save-and-publish path (`save_and_publish`) drains events from the session before saving, so a later command on the stored session does not re-publish them.

### FR-005 CreateStream, StartStream, CancelStream, CloseSession
Each shall call exactly one `*_atomic` repository method (`create_stream_atomic`, `start_stream_atomic`,  `cancel_stream_atomic`, `close_session_atomic`) and then `publish_batch` the returned events; `CloseSession` then calls `evict_session` (an error is logged with `warn!`). `CreateStream` shall validate first (`source_data` must not be `JsonData::Null`), then build the `SourceDocument` outside any repository lock, on the blocking pool under the handler's document permits (one per CPU) when the document is large (about 1000 values, or 32 KiB of text and patch paths, #995); an already decoded command takes one permit. The permit is waited for by the caller's future and held until the document is stored, or refused and released; a refused large document is released on the blocking pool under those permits (#1056). The crate-internal `create_stream_encoded(encoded_len, read)`, used by the HTTP adapter, decodes inside the same job when the input exceeds 32 KiB, so the number of decoded documents does not grow with the number of callers. That job takes a share of the permits weighted by the memory the input may decode to: all permits stand for 4 x `MAX_DESERIALIZE_BYTES` (512 MiB), and an input of `len` bytes takes `ceil(permits * min(len * 128, MAX_DESERIALIZE_BYTES) / 512 MiB)`, at least one, so inputs of 1 MiB and more are decoded at most four at a time. The 512 MiB is what the limit counts, not a ceiling on the heap: a growing container keeps its old allocation, which is not counted, so documents decoded at once may briefly use up to half as much again (768 MiB), besides the encoded bodies; WHEN `create_stream_atomic` fails with `ResourceExhausted` THE SYSTEM SHALL evict ended sessions with zero grace (FR-014) and try once more. Inside a Tokio runtime the command runs in its own task, so the frames of a stream retired to make room are deleted even when the caller is dropped. `DomainError::SessionNotFound` and `StreamNotFound` shall map to `ApplicationError::NotFound` in every command and query handler (one definition, `lookup_error`, #996); every other `DomainError` maps to `ApplicationError::Domain`.
Code: `CommandHandlerGat` impls.

### FR-006 GenerateFrames
The handler shall validate (`max_frames` in `1..=MAX_FRAMES_PER_REQUEST`, passed on as `NonZeroUsize`) and convert `PriorityDto` to `Priority`, then run the delivery in a detached Tokio task, so request cancellation does not cancel it (#889, #888). Without a Tokio runtime it returns an error instead of panicking.
1. `begin_stream_delivery_atomic`, then `delete_frames_for_stream` unconditionally (a `Streaming` stream has no committed frames), then `append_frames`. Only this part runs under `DELIVERY_WALL_LIMIT` (30 s).
2. `complete_stream_delivery_atomic` runs outside the wall limit.
3. Rollback: a purge or append error abandons the claim without deleting; a wall-limit timeout during `begin_stream_delivery_atomic` releases the claim; a later one neither deletes nor abandons (the lease expires and the next delivery purges); `StreamNotDeliverable` deletes then abandons; `ClaimLost` does nothing; a repository error leaves frames and claim.
4. After commit: publish events, increment `pjs_frames_total` (feature `metrics`), and, only while `wants_samples` is true, train the dictionary corpus (feature `compression`, not wasm) in a task of its own that the response does not wait for, so the dictionary can appear after the frames are returned (#1040). A handler runs at most one training task per session, so that one session cannot hold every permit (#1062). A batch is skipped, and not offered again, while its session is training another one or when no per-handler training permit (one per CPU, taken with `try_acquire`) is free. After training, the task releases its frames and, if `session_state` does not report the session as active, evicts its dictionary again; a failed lookup is logged with `warn!`. `CloseSession` lists the streams whose frames it deletes with `session_stream_ids`; neither read copies the session (#1060).
5. Work that grows with the document does not run in one step on the async worker (#1022). Frames are large when their values and text, counted by length without encoding and only up to `INLINE_DOCUMENT_MAX_COST` (32 KiB), pass that limit. A large response is encoded and released on the blocking pool under the document permits, for `generate-frames` and `GET .../frames` alike (#1036), and large frames whose caller is dropped while it waits for a permit, as on a client disconnect, are released on the blocking pool too (#1064); each large training sample is encoded the same way, and training yields between samples. `complete_stream_delivery_atomic` releases the replaced source document on the blocking pool under the delivery permits when the document is large, and `InMemoryFrameStore::delete_frames_for_stream` does the same for a large frame history under its own permits (eviction, purge and discard). `CancelStream` and `CloseSession` run in their own task, as delivery and eviction do, so the releases awaited after their commit (source documents in the repository, frame history) cannot lose events or skip the rest of the cleanup when the caller drops the future.

### FR-007 BatchGenerateFrames (removed)
`BatchGenerateFramesCommand` had no production consumer and was removed (#893).

### FR-008 Event ordering and partial failure
Events of other commands shall be published right after the atomic call. For frame generation, frames are stored before the stream completes, so a failed store publishes nothing and leaves the stream `Streaming` and retryable (#889).

### FR-009 CommandValidator
`CommandValidator` shall collect all violations into `Vec<String>` and the handler shall join them with `"; "` into `ApplicationError::Validation`:
- `validate_create_session` is removed (#769). `max_concurrent_streams` (1..=`MAX_CONCURRENT_STREAMS_PER_SESSION`, 1000) is guaranteed by the `MaxConcurrentStreams` type in `SessionConfig`, and the HTTP handler maps an out-of-range value to 400. The timeout range (1..=`MAX_SESSION_TIMEOUT_SECONDS`, 604800) is guaranteed by the `SessionTimeout` type in `SessionConfig`, so an out-of-range value fails at decode (#596).
- `validate_create_stream`: `source_data` not null.
- `validate_generate_frames`: `max_frames > 0` and `<= MAX_FRAMES_PER_REQUEST` (1000).

### FR-010 ApplicationError
`ApplicationError` shall have variants `Domain(#[from] DomainError)`, `Validation(String)`, `Authorization(String)`, `Concurrency(String)`, `NotFound(String)`, `Conflict(String)`, `Logic(String)`. `ApplicationResult<T> = Result<T, ApplicationError>`. HTTP mapping is defined in the axum adapter (`NotFound` 404, `Validation` 400, `Authorization` 401, `Concurrency`/`Conflict` 409, `Domain`/`Logic` 500).
Code: `application/mod.rs`; `infrastructure/http/axum_adapter.rs` (`IntoResponse for PjsError`).

### FR-011 Shared urgency type
`AdjustmentUrgency` (`Low`, `Medium`, `High`, `Critical`) with `as_level()`, `is_immediate()` and `Ord` shall exist in `application/shared.rs`. It has no consumer in the workspace.

### FR-012 CancelStream

`CancelStreamCommand` shall call `cancel_stream_atomic` and publish the events (#861).

### FR-013 Eviction cleanup

WHEN a command's events contain `StreamEvicted` THE SYSTEM SHALL call `delete_frames_for_stream` for that stream; a failed delete is logged with `warn!` and not propagated.

### FR-014 Session eviction

`SessionCommandHandler::evict_ended_sessions(grace)` shall call `StreamRepositoryGat::evict_ended_sessions`, then for every reported session call `delete_frames_for_stream` per stream and `DictionaryStore::evict_session`, and return the number of sessions removed. Eviction publishes no domain events (#987). A failed delete is logged with `warn!` and does not stop the eviction. Inside a Tokio runtime the work runs in its own task, so a dropped caller does not leave data of a removed session behind.

## 4. Non-Functional Requirements
- NFR-CONC-001: no handler performs find-mutate-save for stream/session mutations except `CreateSession`; concurrent deliveries of one stream are serialized by the claim.
- NFR-SEC-001: `MAX_FRAMES_PER_REQUEST` and `SessionTimeout` (bounded by `MAX_SESSION_TIMEOUT_SECONDS`) bound work and avoid timestamp arithmetic overflow.
- NFR-PERF-001: handlers are monomorphised over `R`, `P`, `F`; no boxed futures.

## 5. Data Model
`SessionCommandHandler { repository: Arc<R>, event_publisher: Arc<P>, dictionary_store: Arc<dyn DictionaryStore>, frame_store: Arc<F> }`. Commands in FR-001.

## 6. Edge Cases and Errors

| Case | Result |
|---|---|
| `CreateSession` with zero streams or zero timeout | `Validation` |
| timeout above 604800 s | `Validation` |
| `CreateStream` with `Null` data | `Validation`, repository not touched |
| unknown session on any atomic command | `NotFound` |
| `StartStream` or `CompleteStream` with unknown stream | `Domain(StreamNotFound)` (HTTP 404, not `NotFound`) |
| `GenerateFrames` with unknown stream | `NotFound` |
| `priority_threshold` of 0 (`Priority` is non-zero) | `Domain(InvalidPriority)` |
| stream not `Streaming` when generating | `Domain(InvalidStreamState)` |
| frame store failure during generation | error returned, nothing published, stream still `Streaming` |
| second generation while one is in flight | 409 |

## 7. Success Criteria
- 32 async unit tests in `command_handlers.rs` pass, including frame-store persistence, concurrency and timeout-overflow cases.
- Events for a command appear exactly once in the publisher.

## 8. Agent Boundaries
- Always: use `*_atomic` repository methods for mutations; store frames before committing a delivery; return `NotFound` for missing session.
- Ask first: adding a field to a command (serialized); changing which `DomainError` become `NotFound`.
- Never: mutate a `StreamSession` outside the repository lock; construct `ApplicationError::Domain` for a missing session or stream.

## 9. Open Questions
- `Start/Close` have no validators.
- No outbox: if `publish_batch` fails after the atomic state change, the state stays changed and drained events are lost.
- `ApplicationError` is not `Clone`/`non_exhaustive`, and carries `String` payloads (stringly typed); `Authorization`, `Concurrency`, `Conflict`, `Logic` have no producer in handlers.
- `AdjustmentUrgency` is dead code.

## 10. See Also
[[055-application-commands/plan|plan]], [[052-domain-gat-ports/spec|052]], [[053-stream-session-aggregate/spec|053]], [[057-in-memory-repositories/spec|057]].
