---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[057-in-memory-repositories/spec|spec]]"
---

# Delta: in-place-stats-and-paging

Issues #995, #999. Merged on 2026-12-27 into [[057-in-memory-repositories/spec|spec]].

## ADDED
- `aggregate_stats`.

## MODIFIED
- FR-004. A large delivery is planned on the blocking pool; a dropped attempt releases its claim.
- FR-005. `find_sessions_by_criteria` copies only the returned page.
