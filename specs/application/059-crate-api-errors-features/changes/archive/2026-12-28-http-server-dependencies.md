---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[059-crate-api-errors-features/spec|spec]]"
---

# Delta: http-server-dependencies

Issue #1033. Merged on 2026-12-28.

## MODIFIED
- FR-008. `sonic-rs` and `bytes` are pulled only by `http-server`, so `simd-avx512` has no effect without it.

## Deviations
none.
