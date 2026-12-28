---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: response-memory-limits

Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-005. A byte budget (256 MiB by default, `PjsAppState::with_max_response_bytes`) bounds the frame response bodies being sent; `generate-frames`, `frames` and `frames/stream` answer 503 with `Retry-After: 60` when it has no room.
- FR-005. `POST .../streams` answers 400 for a document above the patch overhead limit of 64 MiB.
