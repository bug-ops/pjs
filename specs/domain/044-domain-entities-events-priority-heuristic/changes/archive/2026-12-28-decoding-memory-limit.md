---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
---

# Delta: decoding-memory-limit

Merged on 2026-12-28 into [[044-domain-entities-events-priority-heuristic/spec|spec]].

## ADDED
- FR-044-002. A frame payload is decoded without the decoding memory limit and with a nesting limit of 67, so every frame built from a document of at most 64 levels decodes again.
