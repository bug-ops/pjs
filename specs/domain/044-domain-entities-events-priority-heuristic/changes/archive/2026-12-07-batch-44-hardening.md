---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #830, #857, #861, #862, #864. Merged on 2026-12-07 into [[044-domain-entities-events-priority-heuristic/spec|spec]].

## ADDED
- FR-044-013 Frame plan: WHEN `Stream::plan_frames(&self, threshold)` is called on a `Streaming` stream THE SYSTEM SHALL return a `FramePlan` (stream id, skeleton, prioritized patches) without mutating the stream. `Stream::commit_frame_plan(plan, max_frames)` requires `Streaming` and `plan.stream_id == self.id` (else `InvariantViolation`), returns `[Skeleton, Patch x k, Complete]` with `k <= max_frames` (0 allowed) and contiguous sequences, and leaves the stream `Completed`. The patch-only building blocks of FR-044-005 stay.
- FR-044-014 Eviction event: `DomainEvent::StreamEvicted { session_id, stream_id, timestamp }` (tag `stream_evicted`, with its `DomainEventKind`).
- FR-044-015 Finish order: a stream that reaches a terminal state under a session shall record the session's monotonic finish number; it is part of the serialized state. `StreamMap` gains `remove`.

## MODIFIED
- FR-044-005. Was: "every non-object value (scalars and whole arrays) becomes a `Set` patch". Now: an empty object also becomes a `Set` of `{}`, so patch-only reconstruction keeps it. Priority filtering applies to it as to other leaves.
- FR-044-005 and FR-044-011. `LargeUnsigned` is a scalar leaf, treated like `Integer` (skeleton value 0).
- FR-044-009. Was: 11 variants; `SessionTimedOut { timeout_duration: u64 }`, `SessionTimeoutExtended { additional_seconds: u64 }`. Now: 12 variants; the fields are `timeout: Duration` and `additional: Duration`, serialized under the old names as whole seconds (wire JSON unchanged).
- FR-044-010. Was: `SessionState` is `Initializing | Active | Closing | Completed | Failed`. Now: also `Expired`.

## Deviations
Eviction order is a FIFO in session state, not a per-stream finish number (FR-044-015 not adopted). Values withheld by the threshold are absent from the Skeleton (not null placeholders). `source_data` is released on terminal streams. `max_frames` is `NonZeroUsize`. `compute_root_member_priority` added.
