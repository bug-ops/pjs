---
aliases:
  - StreamSession Aggregate Plan
tags:
  - sdd
  - plan
  - domain
  - aggregate
created: 2026-11-15
status: implemented
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
code:
  - crates/pjs-core/src/domain/aggregates/stream_session.rs
verified: 2026-11-15
---

# Plan 053: StreamSession Aggregate (as built)

## Architecture
`StreamSession` sits in `pjs-core::domain::aggregates`. It owns `StreamMap` (from `pjs-domain`), a `VecDeque<DomainEvent>`, and an `Arc<dyn TimeProvider>`.

```mermaid
flowchart TD
  H[command handler] --> R[StreamRepositoryGat *_atomic]
  R -->|lock per session| S[StreamSession]
  S --> M[StreamMap of Stream]
  S --> E[pending_events]
  R -->|take_events| P[EventPublisherGat]
  R -.prepare without lock.-> S
```

## Design decisions
- Two-phase frame generation (`plan_stream_frames`/`DeliveryClaim::prepare` read-only, `commit_stream_frames`/`complete_delivery` mutating) so the repository holds its per-session lock only for the commit.
- Events are collected inside the aggregate and drained by the repository inside the same lock, then published by the handler; events are not published from the domain.
- The clock is injected only at the aggregate; child streams use `Timestamp::now()`.
- Durations use Welford mean plus fixed-alpha EMA; the EMA is exposed as `SessionStats::recent_avg_duration_ms`.
- Session limit is checked by `stats.active_streams`; finished streams do not count.

## Public API surface
`pjson_rs::StreamSession`, `pjson_rs::domain::aggregates::stream_session::{SessionConfig, SessionStats, SessionHealth, StreamSession}`. Methods: `new`, `with_time_provider`, accessors (`id`, `state`, `config`, `stats`, `created_at`, `updated_at`, `expires_at`, `completed_at`, `client`, `duration`, `is_expired`, `is_active`, `streams`, `stream`), mutators listed in spec FR-002..FR-007, FR-011 and FR-012, `is_evictable`, `retained_bytes`, `health_check`, `pending_events`, `take_events`.

## Contracts

| Function | Preconditions | Postconditions | Undefined or caller-risk |
|---|---|---|---|
| `activate` | state `Initializing` | state `Active`, `SessionActivated` queued | error otherwise |
| `create_stream` | `is_active()`, below limit, byte room | `stats.total_streams` and `active_streams` +1, `StreamCreated` queued; oldest finished streams evicted to fit `MAX_SESSION_RETAINED_BYTES` | `TooManyStreams`, `InvalidInput` for a document above the bound |
| `complete_stream` | stream `Streaming` | `completed_streams` +1, duration means updated, `StreamCompleted` queued | `duration_ms` uses `as_millis() as f64` (`jiff::SignedDuration`) |
| `commit_stream_frames` | `is_active()`, stream `Streaming`, plan of the same stream | Skeleton, at most `max_patch_frames` patches and Complete emitted; stream completed | `InvariantViolation` for a plan of another stream |
| `claim_delivery` / `complete_delivery` | `is_active()`, stream `Streaming`, no unexpired claim | one committed delivery per stream (spec FR-005) | `ConcurrencyConflict`, `CompleteRejected` |
| `close` | effective state `Active` or `Expired`, not yet closed | state `Completed`, active streams cancelled, `SessionClosed` queued | `stats.active_streams` reduced per cancelled stream |
| `is_evictable` | none | `true` once ended for `grace` with no live delivery claim | read-only |
| `extend_timeout` | not expired | `expires_at` increased, event queued | expiry overflow returns `InvalidInput` |
| `take_events` | `&mut self` | queue empty | events lost if caller drops them |

## Testing strategy
- Unit tests inside `stream_session.rs` (creation, limits, expiry with `ManualTimeProvider`, EMA, plan-then-commit equivalence, stale-commit rejection, `total_bytes`).
- Integration: `crates/pjs-core/tests/stream_session_comprehensive.rs` (fail, health).
- Property/fuzz: none for the aggregate.

## Security notes
Frame generation is bounded by `max_patch_frames`; retained data by `MAX_SESSION_RETAINED_BYTES` (256 MiB, #985). Session timeouts are bounded by the `SessionTimeout` type.
