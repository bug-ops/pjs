---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
  - "[[044-domain-entities-events-priority-heuristic/spec|044]]"
---

# Delta: close-emits-stream-cancelled

Issue #808. A session close cancelled streams without telling subscribers. Merged into [[053-stream-session-aggregate/spec|spec]] on 2026-12-06.

## MODIFIED
- `close()`: shall cancel every active stream and emit exactly one `StreamCancelled` per stream that was active, before `SessionClosed`. Streams already terminal (`Completed`, `Failed`, `Cancelled`) get no event.
- `force_close_expired()`: shall do the same for streams with `is_active()` before the cancel, emitting each `StreamCancelled` before `SessionTimedOut`. The `cancel()` result is no longer discarded (cancel is infallible for an active stream).
- Timeout vocabulary: `SessionTimedOut` is the only timeout event (`SessionExpired` is merged into it) and `DomainEvent::is_critical()` is true for it.

## REMOVED
- Open Question that `close()` does not emit `StreamCancelled` (resolved), and the mention of the `SessionExpired` event in the "no production caller" question.

## Deviations
none.
