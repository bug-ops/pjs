---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[052-domain-gat-ports/spec|spec]]"
---

# Delta: remove-find-sessions

Issue #1027. Merged on 2026-12-27 into the spec.

## REMOVED
- `StreamRepositoryGat::find_sessions`: no production caller; `find_sessions_by_criteria` and `aggregate_stats` cover the uses.
