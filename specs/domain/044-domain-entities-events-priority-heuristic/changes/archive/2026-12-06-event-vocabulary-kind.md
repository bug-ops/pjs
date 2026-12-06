---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
  - "[[053-stream-session-aggregate/spec|053]]"
  - "[[058-event-metrics-dictionary-adapters/spec|058]]"
---

# Delta: event-vocabulary-kind

Issue #808 (and `EventSubscriber` from #806). Wire-format change for `event_type`; it goes in CHANGELOG. Merged into [[044-domain-entities-events-priority-heuristic/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-044-009 Domain events: `DomainEvent` has 11 variants (down from 20), serialised with the same snake_case `event_type` tag:
  - session: `SessionActivated`, `SessionClosed`, `SessionTimedOut`, `SessionTimeoutExtended`;
  - stream lifecycle: `StreamCreated`, `StreamStarted`, `StreamCompleted`, `StreamFailed { error }`, `StreamCancelled`, `StreamConfigUpdated`;
  - generation: `FramesBatched { frame_count }` (it is emitted, so it stays).
  - `SessionExpired` is merged into `SessionTimedOut`; `SessionTimedOut` becomes critical, so `is_critical()` is true for `StreamFailed` and `SessionTimedOut`.
  - `event_type()` stays and equals `self.kind().as_str()`.
- FR-044-010: `EventSubscriber` declares `fn handle(&self, event: &DomainEvent) -> impl Future<Output = DomainResult<()>> + Send;` (RPITIT; no `HandleFuture` associated type).
- Data Model: the `PerformanceMetrics` of `events` is removed; `BackpressureSignal` stays (a live value object).

## ADDED
- FR-044-012 `DomainEventKind`: a `Copy` enum with one unit variant per `DomainEvent` variant and `as_str() -> &'static str` returning the serde tag. `DomainEvent::kind() -> DomainEventKind` is total.
- Contracts:
  - `kind()` is total, and `kind().as_str()` equals the serde `event_type` tag of the serialised event, for every variant (property test).
  - `InMemoryEventPublisher::events_by_type(k)` returns exactly the stored events of kind `k`.
  - A session close emits one `StreamCancelled` per previously active stream before `SessionClosed` (see the 053 delta).

## REMOVED
- Variants never constructed anywhere: `SessionExpired`, `SkeletonGenerated`, `PatchFramesGenerated`, `PriorityThresholdAdjusted`, `PerformanceMetricsRecorded`, `BackpressureReceived`, `StreamPaused`, `StreamResumed`, `CreditsUpdated` (9; #808). `StreamCancelled` stays and is now emitted.
- Open Question that `DomainEvent` carries raw `u8` priorities (only `FramesBatched`'s `usize` count remains).
- `serde_support::option_stream_id` (its only user was a removed variant).

## Deviations
none.
