---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[074-js-client-wasm-integration/spec|spec]]"
---

# Delta: stop-and-debug-glue

Issues #1018, #1023, #1024. Merged on 2026-12-27 into [[074-js-client-wasm-integration/spec|spec]].

## MODIFIED
- FR-001, FR-002. The Node loader accepts several `export { ... }` lists, as `wasm-pack build --dev` emits.
- FR-003. Was: a stop from a frame listener failed in `free()` and delivery continued. Now: delivery stops and `startStream` rejects.
- FR-005. Was: two `error` events for a rejected input. Now: one.
