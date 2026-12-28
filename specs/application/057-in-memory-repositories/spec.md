---
aliases:
  - In-memory repositories and stores
  - GatInMemoryStreamRepository
tags:
  - sdd
  - spec
  - infrastructure
  - adapters
  - repository
created: 2026-11-15
status: implemented
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[052-domain-gat-ports/spec|Domain GAT ports]]"
  - "[[053-stream-session-aggregate/spec|StreamSession aggregate]]"
  - "[[055-application-commands/spec|Application commands]]"
  - "[[056-application-queries-dto/spec|Application queries]]"
  - "[[008-cursor-pagination-active-sessions/spec|Pagination of active sessions (008)]]"
code:
  - crates/pjs-core/src/infrastructure/adapters/mod.rs
  - crates/pjs-core/src/infrastructure/adapters/gat_memory_repository.rs
  - crates/pjs-core/src/infrastructure/adapters/generic_store.rs
  - crates/pjs-core/src/infrastructure/adapters/frame_store.rs
  - crates/pjs-core/src/infrastructure/adapters/limits.rs
  - crates/pjs-core/tests/gat_repository_comprehensive.rs
  - crates/pjs-core/tests/repositories_comprehensive.rs
  - crates/pjs-core/tests/security_bounded_iteration_integration.rs
verified: 2026-12-07
---

# Spec 057: In-Memory Repository, Frame Store and Limits

> [!info] Verification (2026-11-15)
> **State: implemented.** These are the only implementations of `StreamRepositoryGat` and `FrameStoreGat` and back the HTTP server (`PjsAppState`). There is no persistent adapter.

## 1. Overview

### Problem
The HTTP adapter and tests need thread-safe, bounded, in-process storage for sessions, streams and frames.

### Goal
Document `GatInMemoryStreamRepository`, `InMemoryStore<K, V>` (`SessionStore`), `InMemoryFrameStore` and the limits in `adapters/limits.rs`.

### Out of scope
- Event publisher, metrics, dictionary store: [[058-event-metrics-dictionary-adapters/spec|058]].
- Port contracts: [[052-domain-gat-ports/spec|052]].

## 2. User Stories
- As the HTTP server, I store sessions and run atomic stream operations concurrently without lost updates.
- As an operator, I know the worst-case CPU and memory of a listing or frame read.
- As a test author, I clear the stores between cases.

## 3. Functional Requirements

### FR-001 Generic store
`InMemoryStore<K, V>` (`K: Eq + Hash + Clone + Send + Sync`, `V: Clone + Send + Sync`) shall wrap `Arc<DashMap<K, V>>` and offer `new`, `count`, `is_empty`, `clear`, `all_keys`, `get` (clone), `insert`, `remove`, `retain`, `contains_key`, `filter`, `filter_limited(predicate, result_limit, scan_limit) -> (Vec<V>, bool)`, `read_with` (borrowing lookup without a clone) and `update_with(key, FnOnce(&mut V) -> R) -> Option<R>`. `filter_limited` shall stop after `scan_limit` scanned entries or `result_limit` results and return `true` when either bound stopped the scan. Pre-allocation is capped at 1024. Alias: `SessionStore = InMemoryStore<SessionId, StreamSession>`. `Clone` shares the underlying map.
Code: `generic_store.rs`. Iteration is weakly consistent and in arbitrary order.

### FR-002 Repository state
`GatInMemoryStreamRepository` over `SessionStore` shall implement `StreamRepositoryGat`. `new`, `Default`, `with_limits(max_sessions, max_retained_bytes)`, `session_count`, `clear`, `all_session_ids` are public helpers. It holds at most `max_sessions` sessions (`new`: `DEFAULT_MAX_SESSIONS` = 10 000, equal to `MAX_SCAN_LIMIT`), ended ones included, whose `StreamSession::retained_bytes` sum to at most `max_retained_bytes` (`new`: `DEFAULT_MAX_RETAINED_BYTES` = 1 GiB). `create_stream_atomic` shall, under the shard lock, first apply the session checks (unknown, not active, stream limit, byte room), then reserve only what the new stream adds after the finished streams it retires; a `save_session` that grows the total shall reserve the growth. WHEN the bound would be exceeded THE SYSTEM SHALL return `ResourceExhausted`; IF a stream or session exceeds `max_retained_bytes` by itself THEN THE SYSTEM SHALL return `InvalidInput`. A refusal reserves and retires nothing; every mutation, eviction and `clear` shall keep the total covering the stored sessions plus pending reservations.

### FR-003 Basic operations
`find_session` returns a clone; `session_owner`, `session_state` and `session_stream_ids` read the owner, the state and the stream ids without cloning (#1060); `read_session` runs its closure on the stored session under the shard read lock (#1066); `save_session` is a blind overwrite of a stored session and refuses a new one above the limit with `ResourceExhausted`, the check and insert being one step under an insertion lock; `evict_ended_sessions(grace)` removes, under the shard lock, every session for which `is_evictable` holds, releases their source documents after the lock (FR-004) and reports their stream ids; `session_exists` checks the key.

### FR-004 Atomic operations
`create_stream_atomic`, `start_stream_atomic`,  `cancel_stream_atomic`, `close_session_atomic` and the three delivery methods ([[052-domain-gat-ports/spec|052]] FR-003) shall run the corresponding `StreamSession` method inside `InMemoryStore::update_with` (the DashMap shard write lock); delivery preparation runs outside it, and on the blocking pool under a per-repository permit (one per CPU) when the document is large (#995). Dropping `begin_stream_delivery_atomic` while it waits or prepares releases the claim. `cancel_stream_atomic`, `close_session_atomic`, delivery completion and `evict_ended_sessions` shall not release a source document under the shard lock: they drop it after the lock, on the blocking pool under the same permit when the documents released together are large (#1039); the bytes freed stay reserved until then, and delivery completion releases the replaced document the same way. That await follows the commit, so a caller that drops the future there loses the returned events or evicted ids. `create_stream_atomic` keeps a handle on the document outside the lock and releases a refused one after it, on the blocking pool under the same permit when its charge passes the inline limit (#1056). Unknown sessions give `DomainError::SessionNotFound`, except as the port specifies for delivery completion and abandon. `stream_exists` reads membership without cloning.

### FR-005 Active and criteria queries
`aggregate_stats(owner)` shall visit at most `MAX_SCAN_LIMIT` sessions in place and set `scan_limit_reached` when some were not visited (#999). `find_sessions_by_criteria(criteria, pagination)` shall (1) take `criteria` and `pagination`, which are valid by construction, (2) collect the id and sort key of every match under the same caps, copying no session, (3) set `total_count` to their number, (4) sort by `SessionSortField` if given (`CreatedAt`, `UpdatedAt`, `StreamCount`, `TotalBytes`; ascending or descending), (5) `skip(offset).take(limit)` and copy only those sessions, dropping one that no longer matches, (6) `has_more = offset + limit < total_count`, and return `SessionQueryResult` with `query_duration_ms` and `scan_limit_reached`.
`SessionQueryCriteria::matches` (domain, [[052-domain-gat-ports/spec|052]] FR-017) ANDs these: the owner filter, `states` (exact `SessionState` match via `contains`), `exclude_expired`, `created_after`/`created_before` (inclusive), `has_active_streams`, `min/max_stream_count`, `client_info_pattern` (case-insensitive substring; sessions without client info never match).

### FR-005a Ordering without sort
Without `sort_by` the order is the DashMap iteration order, which is not stable between calls; offset pages may overlap or skip items under concurrent mutation.

### FR-006 Session health (removed)
`get_session_health` and its stats cache were removed (#842).

### FR-007 Stream store (removed)
`GatInMemoryStreamStore` was removed with `StreamStoreGat` (#842).

### FR-008 Frame store
`InMemoryFrameStore` shall implement `FrameStoreGat` with `DashMap<StreamId, VecDeque<Frame>>`. `append_frames` appends in order and evicts the oldest frame when the per-stream cap (`DEFAULT_FRAME_HISTORY_PER_STREAM` = 10 000, or `with_capacity(n)`, `n: NonZeroUsize`) is reached; `get_frames` scans the deque applying `since_sequence` (exclusive), `priority_filter` (inclusive minimum) and `limit`, returning `total_matching` over the full filtered set; `delete_frames_for_stream` removes the stream entry. A zero cap is unrepresentable (#1001). `stream_count()` reports streams with history.

### FR-009 Limits
`adapters/limits.rs` shall define `MAX_SCAN_LIMIT = 10_000`, `MAX_RESULTS_LIMIT = 10_000`, and re-export the domain `MAX_PAGINATION_LIMIT` and `MAX_PAGINATION_OFFSET`.

## 4. Non-Functional Requirements
- NFR-PERF-001: store operations are O(1) per key; listings are O(min(n, 10 000)) plus a sort of at most 10 000 clones; frame reads are linear in the per-stream history (at most 10 000).
- NFR-SEC-001: bounded iteration (scan and result caps) verified by `tests/security_bounded_iteration_integration.rs`.
- NFR-CONC-001: atomic operations on the same session serialize on the DashMap shard lock; `complete_delivery` re-validates epoch and stream state.
- NFR-MEM-001: frame memory bounded at `streams * 10 000` frames; the number of sessions and the estimated bytes of their streams are bounded. One frame store serves all handlers of a repository, because an eviction is reported once.

## 5. Data Model
`InMemoryFrameStore { frames: Arc<DashMap<StreamId, VecDeque<Frame>>>, max_frames_per_stream }`; `append_frames` appends the whole call under one lock (all-or-nothing).

## 6. Edge Cases and Errors

| Case | Result |
|---|---|
| `*_atomic` on unknown session | `SessionNotFound` |
| new session at the limit, or stream or session with no room left | `ResourceExhausted` |
| stream or session above the whole byte bound | `InvalidInput` |
| `Pagination::new` with limit 0 or above 1000 | `InvalidInput` |
| criteria built with `states = Some([])` | `InvalidInput` (from `build`) |
| more than 10 000 sessions | scan stops, `scan_limit_reached = true`, `total_count` reflects only scanned matches |
| `get_frames` unknown stream | empty page |

## 7. Success Criteria
- Unit tests in `gat_memory_repository.rs`, 13 in `generic_store.rs`, 7 in `frame_store.rs`, plus the three integration test files above, pass.
- Concurrent atomic operations preserve `SessionStats` totals.

## 8. Agent Boundaries
- Always: use `update_with` for mutations; apply `filter_limited` to every scan.
- Ask first: introducing a second storage backend; changing the scan or result caps.
- Never: iterate a store without caps on request-path code; call `save_session` concurrently with `*_atomic` on the same id.

## 9. Open Questions
- The session and byte limits are shared by all owners, and live sessions count against them for their whole timeout.
- The byte bound covers stream documents and frames. It does not cover session metadata, events, dictionary training samples (bounded by their own budget) or trained dictionaries of the opt-in dictionary store (up to 112 KiB per session, about 1.1 GiB at 10 000 sessions, bounded only by the session limit).
- `total_count` is the capped scan size, not the true total, once caps are hit; `has_more` inherits the error.
- `InMemoryStore::filter` (unbounded) is `pub` and still available to callers.

## 10. See Also
[[057-in-memory-repositories/plan|plan]], [[008-cursor-pagination-active-sessions/spec|008]], [[056-application-queries-dto/spec|056]], [[058-event-metrics-dictionary-adapters/spec|058]].
