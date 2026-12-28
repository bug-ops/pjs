---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: request-memory-limit

Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-005. A byte budget (256 MiB by default, `PjsAppState::with_max_request_bytes`) bounds the request bodies being received or not decoded yet; the routes that read a body answer 503 with `Retry-After: 60` when it has no room.
