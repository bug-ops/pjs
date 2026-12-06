---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[040-buffer-pool-aligned-alloc/spec|spec]]"
---

# Delta: remove-clone-cleanup-at

Issues #818, #786. Merged into [[040-buffer-pool-aligned-alloc/spec|spec]] on 2026-12-06.

## ADDED
- NFR-TEST-040-002: concurrency acceptance test of the total-memory budget.
- `cleanup()` TTL boundary semantics through the private `cleanup_at(now)`.

## REMOVED
- `impl Clone for AlignedBuffer` and its `.expect` panic path (breaking; no `try_clone`).

## Deviations
none.
