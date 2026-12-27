---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
---

# Delta: exports-map

Issues #910, #1032. Merged on 2026-12-27 into [[073-js-client-core/spec|spec]].

## MODIFIED
- Packaging and WASM loading. Was: no `exports` map; Node ESM imports loaded the CommonJS bundle. Now: an `exports` map, the ESM bundle is `dist/index.mjs`, deep imports do not resolve (breaking).
- FR-009 is unchanged: the deep clone of patch values is faster and keeps null prototypes.
