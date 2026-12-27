---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
---

# Delta: remove-stream-failure-events

Issues #987, #1025. Merged on 2026-12-27 into the spec.

## REMOVED
- `Stream::fail`, `failure_reason` (accessor and wire field), `StreamState::Failed`, `StreamMut::{fail, complete}`.
- `DomainEvent::{SessionTimedOut, SessionTimeoutExtended, StreamFailed}`, their `DomainEventKind`s, `DomainEvent::{is_critical, is_error}`, `serde_support::duration_secs`.
