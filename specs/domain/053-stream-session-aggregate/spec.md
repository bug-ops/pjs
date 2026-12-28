---
aliases:
  - StreamSession Aggregate
  - Session state machine
tags:
  - sdd
  - spec
  - domain
  - aggregate
  - state-machine
created: 2026-11-15
status: implemented
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[052-domain-gat-ports/spec|Domain GAT ports]]"
  - "[[055-application-commands/spec|Application commands]]"
  - "[[032-session-stats-total-bytes-noop/spec|SessionStats total_bytes (032)]]"
code:
  - crates/pjs-core/src/domain/aggregates/stream_session.rs
  - crates/pjs-core/src/domain/aggregates/mod.rs
  - crates/pjs-core/src/domain/config/limits.rs
  - crates/pjs-core/tests/stream_session_comprehensive.rs
  - crates/pjs-domain/src/events/mod.rs
  - crates/pjs-domain/src/entities/stream.rs
verified: 2026-12-25
---

# Spec 053: StreamSession Aggregate

> [!info] Verification (2026-11-15)
> **State: implemented.** `StreamSession` is the aggregate root that owns streams, stats and a pending-event queue. Timeouts are a bounded `SessionTimeout` (#596) and decoding cross-checks stream ids (#573).

## 1. Overview

### Problem
Session-level invariants (state machine, stream limit, expiry, stats, domain events) must live in one aggregate so that adapters and handlers never mutate child streams directly.

### Goal
Document the verified behaviour of `StreamSession`, `SessionConfig`, `SessionStats`, `SessionHealth` and the interaction with `Stream` and `DomainEvent`.

### Out of scope
- `Stream`/`Frame` entity internals and priority computation (crate `pjs-domain`).
- Persistence ([[052-domain-gat-ports/spec|052]], [[057-in-memory-repositories/spec|057]]).
- Stats aggregation exposed over HTTP ([[056-application-queries-dto/spec|056]]).

## 2. User Stories
- As a handler, I create, start, complete and fail streams through the session and get domain events for each change.
- As an operator, I read counters (`SessionStats`) that match what was emitted.
- As a test author, I inject a clock via `TimeProvider` and get deterministic expiry.

## 3. Functional Requirements

### FR-001 Construction
`StreamSession::new(SessionConfig)` shall create a session in `SessionState::Initializing` with a fresh `SessionId`, `expires_at = now + session_timeout` (`SessionTimeout`, serialised as `session_timeout_seconds`), empty `StreamMap`, empty event queue and default stats. `with_time_provider(config, Arc<dyn TimeProvider>)` shall use the injected clock for session-level timestamps only; child `Stream` entities still read the system clock. `SessionConfig::default()`: 10 concurrent streams, 3600 s timeout, compression on, empty metadata.
Code: `stream_session.rs` (`new`, `with_time_provider`, `SessionConfig`).

### FR-002 State machine
The session shall follow:

```mermaid
stateDiagram-v2
  [*] --> Initializing
  Initializing --> Active: activate()
  Active --> Completed: close()
  Expired --> Completed: close()
  Initializing --> Expired: expires_at passed
  Active --> Expired: expires_at passed
```

- `activate()` shall succeed only from `Initializing` and emit `SessionActivated`; otherwise `DomainError::InvalidStateTransition`.
- `close()` shall succeed from `Active` or `Expired` while `completed_at` is unset, cancel every active stream (emitting one `StreamCancelled` each and decrementing `active_streams`), set `Completed` and `completed_at`, then emit `SessionClosed` (#808). `SessionState::Closing` is never observable.
- `is_evictable(grace, now)` shall return `true` when the session ended at least `grace` ago and no delivery claim is live at `now`. A session ends at `completed_at` or, if never closed, at `expires_at` once expired; the end is measured on the session's `TimeProvider`, claims on `now`.
- `state()` shall return `Expired` when the stored state is `Initializing` or `Active` and `now > expires_at`; `is_active()` is `state() == Active`. Creating, starting, generating, batch generating, updating config and completing refuse an expired session with `InvalidSessionState`; cancel and close stay allowed (#864).
Code: `stream_session.rs`. `SessionState` is `#[non_exhaustive]` in `pjs-domain`.

### FR-003 Stream creation and limits
`create_stream(JsonData)` shall require `is_active()` (else `InvalidSessionState`), reject when `stats.active_streams >= max_concurrent_streams` (`TooManyStreams`), insert a `Stream` (built with `Stream::with_clock` from the session's `TimeProvider`, #759) using `default_stream_config`, increment `total_streams` and `active_streams`, emit `StreamCreated`. `create_stream_with_config(document, Option<StreamConfig>)` shall additionally apply the config via `update_stream_config` (emits `StreamConfigUpdated`); the second step cannot fail for a fresh `Preparing` stream and is guarded by a `debug_assert!`.
A session retains at most `MAX_SESSION_RETAINED_BYTES` (256 MiB) as summed by `retained_bytes()` over its streams. WHEN a new stream does not fit THE SYSTEM SHALL evict the oldest finished streams (`StreamEvicted`) until it does. IF the document alone exceeds the bound THE SYSTEM SHALL return `InvalidInput`, and IF the active streams leave no room `TooManyStreams`; both decide before mutating, so a refusal evicts nothing. IF `SourceDocument::encoded_patch_overhead` is above `MAX_STREAM_PATCH_OVERHEAD_BYTES` (64 MiB) THE SYSTEM SHALL return `InvalidInput` before mutating: paths repeat the keys above them, so frames can be many times larger than their document. IF `SourceDocument::deserialized_bytes` of the document is above `MAX_DESERIALIZE_BYTES` ([[042-domain-crate-contract-and-value-objects/spec|042]] FR-042-009) THE SYSTEM SHALL return `InvalidInput` in the same way, so the decode memory limit never stops a stored copy of an accepted document from being deserialized. Frames built from an accepted document are not subject to that limit when they are decoded ([[044-domain-entities-events-priority-heuristic/spec|044]] FR-044-002). `create_stream_with_config` takes a prebuilt `SourceDocument`.
WHEN a document nests arrays and objects deeper than `MAX_DESERIALIZE_DEPTH` (64) THE SYSTEM SHALL refuse it with `InvalidInput` through `create_stream` and `create_stream_with_config`, before mutating, so that a persisted session can always be read back (#1052).
Finished streams never count against the limit (#861). Decoding rejects a session whose `stats.active_streams` differs from the number of active streams.
Code: `create_stream`, `create_stream_with_config`, `update_stream_config`.

### FR-004 Stream lifecycle
- `start_stream(id)`: `Preparing -> Streaming`, emits `StreamStarted`.
- Unknown id: `DomainError::StreamNotFound`. Invalid transition: `InvalidStateTransition` (from `Stream`).
A stream completes only through a committed delivery (FR-005); there is no direct completion and no failure transition (#1025).
Code: `start_stream`.

### FR-005 Frame delivery: claim, store, commit
Frames of a stream come from exactly one committed delivery (#889, #888; `domain/aggregates/delivery.rs`).
- `claim_delivery(stream_id, now: Instant) -> DeliveryClaim` needs an active session and a `Streaming` stream. An unexpired claim yields `ConcurrencyConflict`; otherwise a new `DeliveryEpoch` is registered with `expires_at = now + DELIVERY_LEASE` (35 s; `DELIVERY_WALL_LIMIT` = 30 s).
- `DeliveryClaim::prepare(threshold, max_patch_frames: NonZeroUsize) -> StreamDelivery` plans on a copy of the stream, outside any session lock, and yields `[Skeleton, Patch.., Complete]` ([[044-domain-entities-events-priority-heuristic/spec|044]] FR-044-013).
- `complete_delivery(delivery)` commits only if the epoch is still current: it replaces the stream, counts frames and bytes, completes the stream (`active_streams -= 1` (saturating), `completed_streams += 1`, `average_stream_duration_ms` as the Welford running mean over completed streams and `recent_avg_duration_ms` as an EMA with alpha 0.5 seeded with the first sample, PR #472), emits `FramesBatched`, `StreamCompleted` and any `StreamEvicted`, and releases the claim. `CompleteRejected::ClaimLost` releases nothing; `CompleteRejected::StreamNotDeliverable` (closed, cancelled, evicted, not `Streaming` or modified since the claim) keeps the claim for the caller to abandon after cleanup. A stream withholding values by threshold still completes (#829).
- `abandon_delivery(stream_id, epoch)` releases only a matching epoch and is idempotent.
- The all-streams batch API (`create_priority_frames`, `extract_prioritized_patches_for_active_streams`, `commit_priority_frames`) was removed (#893).
- `priority_threshold` is an inclusive minimum.

### FR-006 Client info
`set_client(ClientInfo)` shall store the client metadata and bump `updated_at`; `client()` returns it (empty by default). `ClientInfo { label, user_agent: Option<ClientText>, ip: Option<IpAddr> }`; `ClientText` is truncated on a char boundary to 256 bytes; persisted wire field names are unchanged (#858).
Status: done. `SessionTimeout` (`NonZeroU32`, `TryFrom<u64>`, 1..=`MAX_SESSION_TIMEOUT_SECONDS` = 7 days, default 3600 s) makes out-of-range timeouts unrepresentable (#596).

### FR-007 Event queue
Every state-changing method shall append a `DomainEvent` to an internal `VecDeque`. `pending_events()` shall expose it read-only; `take_events()` shall drain it. The queue is part of the serialized aggregate.
Code: `add_event`, `take_events`.

### FR-008 Stats
`SessionStats` fields: `total_streams`, `active_streams`, `completed_streams`, `total_frames`, `total_bytes`, `average_stream_duration_ms`, `recent_avg_duration_ms`. `total_bytes` is the sum of `Frame::estimated_size` over emitted frames (counts bytes emitted, so repeated polling of unchanged data re-adds the same bytes). This resolves the dead-field defect described in [[032-session-stats-total-bytes-noop/spec|032]].
Code: `SessionStats`, `commit_*` methods; test `test_create_stream_patch_frames_tracks_total_bytes`.

### FR-009 Health check
`health_check()` shall return `SessionHealth { is_healthy, active_streams, is_expired, uptime_seconds }` where `is_healthy = is_active()`. A failed delivery can be retried, so no stream failure is terminal and health reports none (#997).
Code: `health_check`.

### FR-010 Serialization
`StreamSession` serializes and deserializes through a wire form; the injected `TimeProvider` is not persisted and is restored to `SystemTimeProvider`. The wire form carries `owner`, `next_delivery_epoch` and `delivery_claims` (claims of evicted streams are omitted; decoding validates epoch range, uniqueness and stream, and clamps the lease to 35 s). In process the lease is monotonic (`Instant`); only across serde does it follow the wall clock (#889). `SessionId` uses `pjson_rs_domain::serde_support::session_id`.

### FR-011 Finished-stream retention

WHEN a stream finishes (complete, cancel, close, auto-complete) and the session holds more than `MAX_FINISHED_STREAMS_PER_SESSION` (100) finished streams THE SYSTEM SHALL, in the same call, remove the earliest finished one and queue `StreamEvicted`. The order is a FIFO of stream ids (`finished_streams`) kept in the session and serialized with it, not `completed_at` or the id, so it is deterministic under a fixed clock; decoding rejects a list that disagrees with the streams. Invariant after every operation: finished streams <= 100 (#861).

### FR-012 Cancel

`cancel_stream(id)` shall require an active stream (else `InvalidStateTransition`; unknown id `StreamNotFound`), decrement `active_streams` and emit `StreamCancelled`. It is allowed on an expired session (#861).

### FR-013 Session owner

`StreamSession` shall hold an immutable `owner: Principal` (`StreamSession::new` gives `Principal::Anonymous`). `Principal` is `Anonymous` or `Authenticated(AuthenticatedPrincipal)`; equality includes the authentication scheme and, for bearer tokens, the (issuer, subject) pair, so an API-key name and a token subject with the same text are different owners. `PrincipalName` is 1..=256 bytes without control characters (Unicode Cc, including C0, DEL and C1), the line and paragraph separators U+2028 and U+2029, the bidirectional formatting characters (U+061C, U+200E, U+200F, U+202A-U+202E, U+2066-U+2069), any other Unicode Cf format character, or any `Default_Ignorable_Code_Point` (Unicode 18.0, explicit static table) except U+200C ZWNJ and U+200D ZWJ; every such character gives `InvalidPrincipalName::ControlCharacter`, also on deserialization (#824, #907, #964, #968). This refuses names with any variation selector (the emoji selector U+FE0F, those of ideographic variation sequences U+E0100-U+E01EF, the Mongolian variation selectors U+180B-U+180D and U+180F) or Hangul filler, wherever a `PrincipalName` is built: token `sub` and `iss`, API key owner names and the owner of a stored session. The table must be refreshed on Unicode upgrades; confusable and homoglyph policy is out of scope.

## 4. Non-Functional Requirements
- NFR-PERF-001: `DeliveryClaim::prepare` traverses the source document and must run outside the repository lock.
- NFR-TEST-001: all FRs covered by `tests/stream_session_comprehensive.rs` (`ManualTimeProvider`) and unit tests in `stream_session.rs`.

## 5. Data Model
`StreamSession { id, profile: Arc<{ owner, config, client }> (shared by clones, #1020), delivery claims, state, stats, created_at, updated_at, expires_at, completed_at, streams: StreamMap, pending_events: VecDeque<DomainEvent>, finished_streams: VecDeque<StreamId>, time_provider }`. `StreamState`: `Preparing | Streaming | Completed | Cancelled` (`#[non_exhaustive]`). `StreamMap` wraps `HashMap<StreamId, Stream>`.

## 6. Edge Cases and Errors

| Case | Result |
|---|---|
| `activate()` when not `Initializing` | `InvalidStateTransition` |
| `create_stream` on expired or non-`Active` session | `InvalidSessionState` |
| `create_stream` at limit, or active streams leave no byte room | `TooManyStreams` |
| `create_stream` of a document above the session byte bound | `InvalidInput` |
| `create_stream` of a document nested deeper than 64 arrays and objects | `InvalidInput` |
| `create_stream` of a document too large to deserialize again | `InvalidInput` |
| `close()` from `Initializing` (unexpired) or after a close | `InvalidStateTransition` |
| second `claim_delivery` while a claim is unexpired | `ConcurrencyConflict` |
| `complete_delivery` for a stream finished since the claim | `CompleteRejected::StreamNotDeliverable` |
| Decoded session holding a stream whose `session_id` differs from the session id | rejected at decode (#573) |
| `session_timeout_seconds` 0 or above 604800 | rejected by `SessionTimeout::try_from` (decode error) |

## 7. Success Criteria
- `cargo nextest run -p pjson-rs stream_session` passes.
- `stats.active_streams` equals the number of `Preparing`/`Streaming` streams after every operation, including `cancel_stream` and `close()`.

## 8. Agent Boundaries
- Always: mutate streams only through the aggregate; emit an event for every state change; keep delivery preparation off the lock.
- Ask first: changing `SessionConfig` field types (public, serialized); changing event payloads (wire format, `DomainEvent` is tagged JSON).
- Never: call `Stream` mutators from handlers or adapters; bypass `take_events` inside `*_atomic` repository methods.

## 9. Open Questions
- An expired session is evicted without events ([[055-application-commands/spec|055]] FR-014).
- `SessionConfig` fields are `pub`; both `max_concurrent_streams` (`MaxConcurrentStreams`, 1..=1000, #769) and the timeout range are typed.
- `pending_events` is unbounded if no caller drains it; only `*_atomic` methods and `save_and_publish` drain.
- Streams of closed sessions drop their frames at close; those of expired sessions keep them until eviction.

## 10. See Also
[[053-stream-session-aggregate/plan|plan]], [[052-domain-gat-ports/spec|052]], [[055-application-commands/spec|055]], `crates/pjs-domain/src/events/mod.rs` for the `DomainEvent` variants.
