---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
---

# Delta: patch-values-and-http-errors

Issues #979, #980, #998, #1001 (item 4), #1013, #1019. Merged on 2026-12-27 into [[073-js-client-core/spec|spec]].

## ADDED
- FR-017. Failed HTTP responses keep the status, server error text and `Retry-After`.

## MODIFIED
- FR-007. Was: priority 0..=100. Now: 1..=255, and `set`/`append` require a `value`.
- FR-009. Was: non-root `set` and `append` stored the frame's value objects, a nested `merge` copied the target, and a `set` or `append` without a value was applied. Now: values are cloned, `merge` is in place, and such a patch is skipped.

## REMOVED
- Unused helpers `calculateHeuristicPriority`, `debounce` and `throttle` (never exported by the package).
