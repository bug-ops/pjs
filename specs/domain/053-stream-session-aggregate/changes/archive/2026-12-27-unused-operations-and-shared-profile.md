---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: unused-operations-and-shared-profile

Issues #997, #998, #1020. Merged on 2026-12-27 into [[053-stream-session-aggregate/spec|spec]].

## MODIFIED
- FR-009. `is_healthy` is `is_active()`.
- Data model. `owner`, `config` and `client` are shared by clones; the wire format is unchanged.

## REMOVED
- `fail_stream`, `SessionStats.failed_streams`, `SessionHealth.failed_streams`.
- `plan_stream_frames`, `commit_stream_frames`, `extend_timeout`.
