---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[058-event-metrics-dictionary-adapters/spec|spec]]"
  - "[[044-domain-entities-events-priority-heuristic/spec|044]]"
---

# Delta: remove-metrics-collector-event-kind

Issues #807 (metrics collector removed) and #808 (typed event kinds). Merged into [[058-event-metrics-dictionary-adapters/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-005: `events_by_type(DomainEventKind)` returns exactly the stored events of that kind; the string overload is gone.
- Section 5 Data Model: `StoredEvent { id, kind: DomainEventKind, session_id, timestamp, metadata, sequence }` replaces the `event_type: String` field.
- Status line: `InMemoryEventPublisher` and `InMemoryDictionaryStore` are the remaining adapters; the collector is gone.

## REMOVED
- FR-006 Metrics collector: `InMemoryMetricsCollector`, `PerformanceMetrics`, `SessionMetrics`, `StreamMetrics`, `TimestampedMetrics` (`infrastructure/adapters/metrics_collector.rs` is deleted, with its re-exports in `adapters/mod.rs`, `infrastructure/mod.rs` and `lib.rs`). `PerformanceMetrics` of the metrics collector and the orphaned `events::PerformanceMetrics` go together.
- The 7 `metrics_collector.rs` tests from NFR-TEST-001; the collector agent boundary.
- Open Questions: the unused and unbounded collector, and "`StoredEvent.event_type` is a `String`" (resolved by `kind`).

## Deviations
none.
