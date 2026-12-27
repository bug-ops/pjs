---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[056-application-queries-dto/spec|spec]]"
---

# Delta: stats-aggregate-and-response-types

Issues #998, #999, #1001. Merged on 2026-12-27 into [[056-application-queries-dto/spec|spec]].

## MODIFIED
- FR-008. Stats come from `aggregate_stats` and report `scan_limit_reached`.
- `SessionResponse` and `SessionsResponse` no longer implement `Deserialize`.

## REMOVED
- `GetStreamsForSessionQuery` and `StreamsResponse`.
