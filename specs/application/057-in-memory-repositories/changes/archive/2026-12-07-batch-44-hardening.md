---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[057-in-memory-repositories/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #843, #861. Merged on 2026-12-07 into [[057-in-memory-repositories/spec|spec]].

## MODIFIED
- FR-004. Was: `create_stream_patch_frames_atomic` extracts patches on a snapshot. Now: `generate_stream_frames_atomic` plans on the snapshot without the lock and commits with `commit_stream_frames` inside `update_with`; `cancel_stream_atomic` is added.
- FR-005. Was: the adapter's `matches_criteria` ANDs the filters. Now: it calls `SessionQueryCriteria::matches` (same rules); `has_active_streams` is `any(is_active)`.

## REMOVED
- The adapter's own `matches_criteria`.

## Deviations
Generation clones only the target stream (`read_with`).
