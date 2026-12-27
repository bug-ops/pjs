---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[070-wasm-bindings-api/spec|spec]]"
---

# Delta: callback-exceptions

Issue #994. Merged on 2026-12-27 into [[070-wasm-bindings-api/spec|spec]].

## MODIFIED
- FR-010. Was: callback exceptions are swallowed. Now: the first one stops delivery and `start` throws it.
