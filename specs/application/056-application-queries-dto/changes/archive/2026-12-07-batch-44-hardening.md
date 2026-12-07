---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[056-application-queries-dto/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #843, #845, #864. Merged on 2026-12-07 into [[056-application-queries-dto/spec|spec]].

## MODIFIED
- FR-005. `filters.state` may be `Expired`; the default (`Active`, `exclude_expired`) does not list expired sessions. `sort_order` is the domain `SortOrder` (re-exported), default `Ascending`. Session responses report `state` as `Expired` for an expired session.
- FR-007. Was: cap `limit` to `MAX_FRAMES_PAGE_SIZE` (= 1000). Now: `MAX_FRAMES_PAGE_SIZE` = 1002; an evicted stream is `NotFound`.
- FR-008. Expired sessions are not counted as active.

## Deviations
The frames query uses `stream_exists`; finished streams return `"source_data": null`.
