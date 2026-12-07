---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[039-partial-json-jiter-parser/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #830, #860. Merged on 2026-12-07 into [[039-partial-json-jiter-parser/spec|spec]].

## MODIFIED
- FR-039-005. Add `JiterConfig: From<&ValidatedSecurityConfig>` taking `max_input_size` and `max_depth`.
- FR-039-006. Was: an integer outside `i64` becomes a lossy `Float` with `BigIntLossyConversion`. Now: values in `i64::MAX+1 ..= u64::MAX` become exact `LargeUnsigned` with no diagnostic; only values outside both ranges stay lossy.

## Deviations
none.
