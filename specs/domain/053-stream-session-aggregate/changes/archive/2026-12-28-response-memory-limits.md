---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: response-memory-limits

Merged on 2026-12-28 into [[053-stream-session-aggregate/spec|spec]].

## ADDED
- FR-003. A document whose patch frames would take more than 64 MiB besides the values is refused with `InvalidInput`.
