---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[042-domain-crate-contract-and-value-objects/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #830. Merged on 2026-12-07 into [[042-domain-crate-contract-and-value-objects/spec|spec]].

## ADDED
- FR-042-013 `LargeUnsigned`: a newtype for integers in `i64::MAX + 1 ..= u64::MAX`. `TryFrom<u64>` shall succeed only for values above `i64::MAX`; `get()` returns the `u64`.

## MODIFIED
- FR-042-007. Was: variants `Null, Bool, Integer(i64), Float, String, Array, Object`. Now: also `LargeUnsigned(LargeUnsigned)`. Add `From<u64>` (canonical: `Integer` up to `i64::MAX`, else `LargeUnsigned`) and `as_u64()`; `as_f64()` is documented as lossy for large integers. `From<serde_json::Value>` tries `as_u64` before the float branch.
- FR-042-009. Was: "maps `u64` above `i64::MAX` to `Float`". Now: maps it to `LargeUnsigned`; `Serialize` emits it with `serialize_u64`, so `u64::MAX` round-trips exactly.

## Deviations
none.
