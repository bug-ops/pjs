---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[057-in-memory-repositories/spec|spec]]"
  - "[[052-domain-gat-ports/spec|052]]"
---

# Delta: stream-state-transition

Issue #808 (and the `async fn` port impls of #806). Merged into [[057-in-memory-repositories/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-007 `find_streams_by_session`: matches on session id, `StreamState` (`Preparing`, `Streaming`, `Completed`, `Failed`, `Cancelled`; no name mapping), `created_after`, `has_frames`.
- FR-007 `update_stream_status(stream_id, StreamTransition)` with `StreamTransition { Start, Complete, Fail { reason: String }, Cancel }`:
  - `Start` calls `start_streaming`, `Complete` calls `complete`, `Fail { reason }` calls `fail(reason)` and stores the reason verbatim, `Cancel` calls `cancel`;
  - an unknown id returns `StreamNotFound`;
  - a transition the stream state forbids returns `InvalidStateTransition`; there is no `Paused` or `Created` target.
- All adapters (`GatInMemoryStreamRepository`, `GatInMemoryStreamStore`, `InMemoryFrameStore`) implement their ports with `async fn` (RPITIT, see the 052 delta).

## REMOVED
- The "`Paused` and `Created` return `InvalidStateTransition`" rule, the edge case row `update_stream_status(Paused)`, the fixed failure reason `"Status update to Failed"`, and the Open Question "`StreamStatus::Paused` unsupported".

## Deviations
none.
