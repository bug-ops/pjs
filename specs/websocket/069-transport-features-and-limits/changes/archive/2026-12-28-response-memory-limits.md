---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[069-transport-features-and-limits/spec|spec]]"
---

# Delta: response-memory-limits

Merged on 2026-12-28 into [[069-transport-features-and-limits/spec|spec]].

## ADDED
- FR-004. The server decodes text frames above 2 KiB under weighted plan permits, so the memory of documents being decoded does not grow with the number of connections; smaller messages are answered without waiting.
