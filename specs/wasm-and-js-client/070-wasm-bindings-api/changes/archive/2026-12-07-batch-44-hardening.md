---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[070-wasm-bindings-api/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #830, #865. Merged on 2026-12-07 into [[070-wasm-bindings-api/spec|spec]].

## ADDED
- FR-012 Result conversion: every JS value returned by `pjs-wasm` shall equal `JSON.parse(serde_json::to_string(value))`: plain objects, integers beyond 2^53 become the nearest double, nothing throws.

## MODIFIED
- FR-003/FR-004. Was: returned through `serde_wasm_bindgen` (objects arrived as `Map`). Now: per FR-012.
- FR-005. `LargeUnsigned` leaves are treated like integers.

## Deviations
none.
