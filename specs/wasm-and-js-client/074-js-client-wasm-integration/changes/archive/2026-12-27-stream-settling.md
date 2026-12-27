---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[074-js-client-wasm-integration/spec|spec]]"
---

# Delta: stream-settling

Issues #993, #994, #1002. Merged on 2026-12-27 into [[074-js-client-wasm-integration/spec|spec]].

## MODIFIED
- FR-005. Was: two `Complete` frames per stream. Now: one, carrying `total_frames`.
- FR-006. Was: `stream()` freed the stream inside a callback and never settled. Now: it frees after `start()` returns and rejects once.
