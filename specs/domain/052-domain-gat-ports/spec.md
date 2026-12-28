---
aliases:
  - Domain GAT Ports
  - gat_port macro and port contracts
tags:
  - sdd
  - spec
  - domain
  - ports
  - gat
  - hexagonal
created: 2026-11-15
status: implemented
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[053-stream-session-aggregate/spec|StreamSession aggregate]]"
  - "[[057-in-memory-repositories/spec|In-memory adapters]]"
  - "[[058-event-metrics-dictionary-adapters/spec|Event, metrics, dictionary adapters]]"
  - "[[008-cursor-pagination-active-sessions/spec|Cursor pagination (008)]]"
  - "[[011-zstd-dictionary-compression/spec|zstd dictionary (011)]]"
code:
  - crates/pjs-core/src/domain/macros.rs
  - crates/pjs-core/src/domain/ports/mod.rs
  - crates/pjs-core/src/domain/ports/gat.rs
  - crates/pjs-core/src/domain/ports/repositories.rs
  - crates/pjs-core/src/domain/ports/dictionary_store.rs
  - crates/pjs-core/src/domain/config/limits.rs
  - crates/pjs-core/tests/domain_ports_test.rs
verified: 2026-12-07
---

# Spec 052: Domain GAT Ports

> [!info] Verification (2026-11-15)
> **State: implemented.** Documented from code at HEAD `dcf9b11`, synced 2026-12-06 (#806, #807, #808). Three ports remain and all are used end-to-end (`StreamRepositoryGat`, `FrameStoreGat`, `EventPublisherGat`; the unused `StreamStoreGat` was removed in #842); the 11 never-implemented port traits, the writer types and `FrameSinkGatExt` were removed (#807). Ports are declared with stable return-position `impl Trait` in traits (#806).

## 1. Overview

### Problem
The domain needs async storage, publishing and I/O contracts that do not force `async_trait` boxing on hot paths and that keep infrastructure types out of the domain layer.

### Goal
Document the contract of every port under `domain/ports/`: how it is declared (`gat_port!`), what each method guarantees, and the supporting query types (`Pagination<S>`, `SessionQueryCriteria`, `OwnerFilter`) and domain limits (`domain/config`).

### Out of scope
- The `StreamSession` aggregate itself: [[053-stream-session-aggregate/spec|053]].
- In-memory implementations: [[057-in-memory-repositories/spec|057]], [[058-event-metrics-dictionary-adapters/spec|058]].
- The zstd dictionary algorithm: [[011-zstd-dictionary-compression/spec|011]].
- Wire protocol: `docs/architecture/SPECIFICATION.md`.

## 2. User Stories
- As an adapter author, I implement a port trait with plain `async fn` and get static dispatch.
- As an application-layer author, I depend only on port traits and never on a concrete store.
- As a reviewer, I can read one place to learn which port methods are atomic and which are blind overwrites.

## 3. Functional Requirements

### FR-001 `gat_port!` declares a port from `async fn` syntax
When a trait is declared inside `gat_port! { ... }`, the macro shall emit `pub trait X: Send + Sync` with, per `async fn m(..) -> T;`, the method `fn m(..) -> impl ::core::future::Future<Output = DomainResult<T>> + ::core::marker::Send;` (return-position `impl Trait` in traits, stable; no associated future types, no nightly feature, no `pastey`). Implementors may write `async fn m(..)`. Supports `&self` and `&mut self` receivers. Every method therefore returns `DomainResult<T>`.
A method may declare type parameters, `async fn m<T: Bound>(..)`, which are passed through to the generated method (#1066). Code: `domain/macros.rs` (`gat_port!`, re-exported as `pjson_rs::domain::macros::gat_port`).

### FR-002 Frame source and sink (removed)
`FrameSourceGat`, `FrameSinkGat` and `FrameSinkGatExt` had only test mocks and were removed (#807).

### FR-003 `StreamRepositoryGat` is the session persistence port
The port shall provide `find_session`, `session_owner(id) -> Option<Principal>`, `session_state(id) -> Option<SessionState>` and `session_stream_ids(id) -> Vec<StreamId>` (none for an unknown session; the three must not copy the session, #1060), `read_session<T>(id, FnOnce(&StreamSession) -> T) -> Option<T>` (applies the closure to the stored session without copying it, possibly under a lock, so the closure must be short, must not block and must not call back into the repository; `None` for an unknown session, #1066), `save_session` (a bounded implementation returns `ResourceExhausted` for a new session, or an update that grows what a session retains, when there is no room, and `InvalidInput` for one that could never fit), `evict_ended_sessions(grace) -> Vec<EvictedSession { session_id, stream_ids }>` (removes every session for which `StreamSession::is_evictable` holds, atomically with the check), `aggregate_stats(owner) -> SystemTotals` (sums in place and reports a truncated scan, #999), `find_sessions_by_criteria`, `session_exists`, `stream_exists(session_id, stream_id)` (cheap membership check), and the atomic read-modify-write methods `create_stream_atomic`, `start_stream_atomic`,  `cancel_stream_atomic`, `begin_stream_delivery_atomic` (claim under the lock, prepare outside it, release on a prepare error), `complete_stream_delivery_atomic`, `abandon_stream_delivery_atomic` (succeeds for an unknown session) and `close_session_atomic` (#824, #889, #892, #893). `create_stream_atomic` takes a `SourceDocument` built by the caller, so no lock is held while it is traversed, and returns `ResourceExhausted` when a bounded implementation has no room for a stream the session would accept; a stream the session refuses reports that refusal instead, because callers free room on `ResourceExhausted`. A refused document is not released under a lock (#1056).
- `save_session` is a blind overwrite and shall not be mixed with `*_atomic` calls on the same session id (documented race, issue #457).
- Event-producing `*_atomic` methods shall apply the corresponding `StreamSession` method under a per-session mutation and return **all** events pending on the session at drain time.
- `*_atomic` methods return `DomainError::SessionNotFound` for an unknown session id, except `abandon_stream_delivery_atomic` and `complete_stream_delivery_atomic`, which reports it as `StreamNotDeliverable` inside `Ok`. An `Err` from completion means the outcome is unknown: the caller keeps the stored frames and lets the claim expire.
- `priority_threshold` is an inclusive minimum.
Code: `domain/ports/gat.rs` (`StreamRepositoryGat`).

### FR-004 `StreamStoreGat` (removed)
`StreamStoreGat`, `StreamStatistics`, `StreamFilter` (with its builder, `NonEmptyStatuses`, `FramePresence`), `StreamTransition` and `SessionHealthSnapshot` had no production caller and were removed (#842). `PriorityDistribution` stays (domain events use it).

### FR-005 `FrameStoreGat` persists emitted frames
The port shall provide `append_frames` (all-or-nothing: on `Err` no frame of the call is stored, #889), `get_frames(stream_id, since_sequence, priority_filter, limit) -> FrameStorePage`, `delete_frames_for_stream`. `since_sequence` is exclusive (`sequence > since`), `priority_filter` is an inclusive minimum, `FrameStorePage::total_matching` counts matches before `limit`. Implementations shall keep append order and bound per-stream memory.
Code: `domain/ports/gat.rs` (`FrameStoreGat`, `FrameStorePage`). Delivered by PR #272.

### FR-006 `EventPublisherGat` publishes domain events
The port shall provide `publish(event)` and `publish_batch(events)`. `DomainEvent` has no identity; an implementation that stores events under a key shall mint a fresh `EventId` at publish time and shall not derive identity from event content.
Code: `domain/ports/gat.rs`.

### FR-007 Metrics ports (removed)
`MetricsCollectorGat` and `SessionMetricsGat` were removed with their only adapter (#807).

### FR-008 Declared-but-unimplemented ports (removed)
`FrameRepositoryGat`, `EventStoreGat`, `CacheGat` (with `CacheExtensions`), `SessionTransactionGat`, `FrameWriterGat`, `WriterFactoryGat` and `ConnectionMonitorGat` were removed (#807); 11 port traits in total.

### FR-009 Pagination is generic over sort vocabulary
`Pagination<S>` (private `offset`, `limit`, `sort_by: Option<S>`, `sort_order`, read through accessors) shall be used via the alias `SessionPagination = Pagination<SessionSortField>`. `Default` is offset 0, limit 50, ascending. `Pagination::new(offset, limit) -> DomainResult<Self>` shall reject `limit == 0`, `limit > MAX_PAGINATION_LIMIT` (1000) and `offset > MAX_PAGINATION_OFFSET` (1_000_000) as `DomainError::InvalidInput`; `with_sort(sort_by, order)` sets the ordering. A `Pagination` therefore cannot hold out-of-range values, and `validate()` no longer exists (#604). `SessionSortField` (`CreatedAt`, `UpdatedAt`, `StreamCount`, `TotalBytes`) is serde `snake_case`; PR #504.
Code: `domain/ports/repositories.rs`.

### FR-010 Query criteria validate at construction
`SessionQueryCriteria` has private fields, no `Default` and no constructor without an owner filter: `SessionQueryCriteria::new(OwnerFilter)` and the builder require `OwnerFilter::{Any, Only(Principal)}` (#824). `build() -> DomainResult<_>` shall reject `min_stream_count > max_stream_count`, `created_after > created_before`, and an empty `states` vector (`None` means no filter). `states` is `Option<Vec<SessionState>>`, so an invalid state cannot be expressed (#754).
Status: done.
Code: `domain/ports/repositories.rs`.

### FR-011 Writer and connection value types (removed)
`domain/ports/writer.rs` (`WriterConfig`, `WriterMetrics`, `BackpressureStrategy`, `ConnectionState`, `ConnectionMetrics`) served only the removed writer ports and was deleted (#807).

### FR-012 `TimeProvider` makes clocks injectable
`TimeProvider: Send + Sync` shall expose `now()` and default `now_millis()`; `SystemTimeProvider` is the default. `StreamSession::with_time_provider` accepts it. PR #369.
Code: `domain/ports/mod.rs`.

### FR-013 `DictionaryStore` is a boxed-future port, not GAT
`DictionaryStore: Send + Sync` shall return `DictionaryFuture<'a, T> = Pin<Box<dyn Future<Output = DomainResult<T>> + Send + 'a>>`. Methods `get_dictionary(SessionId) -> Option<Arc<TrainedDictionary>>`, `train_if_ready(SessionId, Vec<u8>)`, `evict_session(SessionId)` (frees the dictionary and corpus) and the synchronous `wants_samples(SessionId) -> bool` are always present. `wants_samples` is cheap, never creates per-session state or refreshes its TTL, may return true spuriously and never returns false while the store would still train: the port is no longer feature-gated and depends only on `pjson-rs-domain` types (#605). `get_dictionary` returns `Ok(None)` until training completes; `train_if_ready` fires training exactly once. `NoopDictionaryStore` is the default.
Code: `domain/ports/dictionary_store.rs`. Implementation: [[058-event-metrics-dictionary-adapters/spec|058]].

### FR-014 Domain limits
The crate shall define `MAX_PAGINATION_LIMIT = 1_000`, `MAX_PAGINATION_OFFSET = 1_000_000`, `DEFAULT_FRAME_HISTORY_PER_STREAM = 10_000`, `MAX_FRAMES_PER_REQUEST = 1_000` (must not exceed the frame history), `MAX_SESSION_TIMEOUT_SECONDS = 604_800`, `MAX_FRAMES_PAGE_SIZE = MAX_FRAMES_PER_REQUEST + 2` (Skeleton and Complete), `MAX_FINISHED_STREAMS_PER_SESSION = 100`. Compile-time `const` assertions in unit tests pin the relations.
Code: `domain/config/limits.rs`, `domain/config/mod.rs`. Config validation of `PjsConfig` is a separate concern: [[018-config-validation-startup/spec|018]].

### FR-015 Handler and subscriber traits share the port shape
`CommandHandlerGat<C>` and `QueryHandlerGat<Q>` (`application/handlers`) declare `fn handle(&self, c: T) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;`, and `pjson_rs_domain::events::EventSubscriber` declares `fn handle(&self, event: &DomainEvent) -> impl Future<Output = DomainResult<()>> + Send;` (stable inside the 1.89 MSRV of `pjs-domain`). See [[055-application-commands/spec|055]] and [[056-application-queries-dto/spec|056]].

### FR-016 One `SortOrder`

`SortOrder` shall be one domain type (serde, aliases `asc`/`desc`), re-exported by `application::queries` (#845).

### FR-017 Criteria matching

`SessionQueryCriteria::matches(&self, &StreamSession) -> bool` shall be the only implementation of the criteria rules, including the owner filter, and shall be pure; adapters and `test_support` call it (#843, #824).

## 4. Non-Functional Requirements
- NFR-PERF-001: ports on the request path (FR-003..FR-006) return statically dispatched `impl Future`, so no per-call `Box<dyn Future>`; `DictionaryStore` is exempt by design (called at most once per dictionary request and per sample). Evidence: `crates/pjs-bench/benches/gat_query_benchmarks.rs`.
- NFR-SEC-001: every iteration or page size reachable from untrusted input is capped by `MAX_PAGINATION_LIMIT`/`MAX_PAGINATION_OFFSET` (tested in `repositories.rs` unit tests).

## 5. Data Model
`FrameStorePage`, `SessionQueryResult { sessions, total_count, has_more, query_duration_ms, scan_limit_reached }`, `OwnerFilter`, `SortOrder` (`Ascending`, `Descending`). The stream vocabulary is the domain `StreamState` (`Preparing`, `Streaming`, `Completed`, `Failed`, `Cancelled`). `Principal` is defined in `domain/principal.rs` ([[053-stream-session-aggregate/spec|053]] FR-013).

## 6. Edge Cases and Errors
Port errors are `DomainError` (`#[non_exhaustive]`): `SessionNotFound`, `StreamNotFound`, `InvalidInput`, `InvalidStateTransition`, `InvalidStreamState`, `InvalidSessionState`, `TooManyStreams`, `InvariantViolation`, `NotFound`, `ConcurrencyConflict`, `Logic`, `Io`, `CompressionError`, `InvalidFrame`, `InvalidPriority`, `InvalidPath`.

| Situation | Result |
|---|---|
| `Pagination::new` with limit 0 or `> 1000`, or offset `> 1_000_000` | `InvalidInput` |
| `SessionQueryCriteria` built with `states == Some([])` | `InvalidInput` |
| `*_atomic` on unknown session | `SessionNotFound` |

## 7. Success Criteria
- `cargo nextest run -p pjson-rs domain::ports` and `tests/domain_ports_test.rs` pass.
- Application handlers compile against the port traits only.
- No `#![feature(impl_trait_in_assoc_type)]` remains; `cargo +1.100 check -p pjson-rs --all-features --all-targets --locked` passes.

## 8. Agent Boundaries
- Always: declare new async ports with `gat_port!` (or the same `impl Future + Send` method shape); return `DomainResult`; document atomicity and ordering in the method doc.
- Ask first: adding a method to a port with existing implementations; adding a new non-GAT (boxed) port.
- Never: put `axum`, `tokio::net`, `reqwest`, filesystem types in a port signature; add `async_trait`.

## 9. Open Questions
- `SessionQueryCriteria::client_info_pattern` is a `String`, not a validated type.
- `gat_port!` bound is always `Send + Sync`; no port can opt out.
- `CLAUDE.md` lists the port set as five traits; `domain::ports` exports three GAT storage and publish traits.

## 10. See Also
[[052-domain-gat-ports/plan|plan]], `docs/architecture/SPECIFICATION.md`, [[055-application-commands/spec|055]], [[056-application-queries-dto/spec|056]], [[053-stream-session-aggregate/spec|053]].
