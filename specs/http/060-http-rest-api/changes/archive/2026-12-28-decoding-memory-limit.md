---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: decoding-memory-limit

Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-005. `POST .../streams` answers 400 for a document that needs more than 128 MiB when decoded. A document that repeats object keys can reach this limit although its stored form would fit a session.
