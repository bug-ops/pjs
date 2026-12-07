---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[063-http-streaming-negotiation/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829. Merged on 2026-12-07 into [[063-http-streaming-negotiation/spec|spec]].

## MODIFIED
- FR-001. Was: page capped by `MAX_PAGINATION_LIMIT` (1000). Now: capped by `MAX_FRAMES_PAGE_SIZE` (1002), for this route and `GET .../frames`. The first frame of a generated stream is the Skeleton and the last is Complete; both are `CRITICAL`, so any `priority` filter keeps them. An evicted stream answers 404.

## Deviations
none.
