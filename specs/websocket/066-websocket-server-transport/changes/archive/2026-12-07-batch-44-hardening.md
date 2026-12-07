---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[066-websocket-server-transport/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #875. Merged on 2026-12-07 into [[066-websocket-server-transport/spec|spec]].

## MODIFIED
- FR-011. Was: priority of a unit is `priority_mapping[top-level key]`, else `Priority::HIGH`. Now: else `compute_priority` with the default heuristic (built once per plan) on `$.<key>` and the value's shape, as HTTP and WASM do. Units without a top-level key are unchanged.
- Out of Scope and Open Questions entries saying heuristic priorities are not computed no longer apply.

## Deviations
`ROOT_ENTRY_COST` raised from 38 to 44 (not in the delta).
