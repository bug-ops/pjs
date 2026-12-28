---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: query-response-limit

Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-005. The session list, search and session response bodies are charged to the response budget and answered with 503 and `Retry-After: 60` when it has no room.
