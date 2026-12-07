---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[064-http-axum-extension/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #867, #868. Merged on 2026-12-07 into [[064-http-axum-extension/spec|spec]].

## MODIFIED
- FR-004. The shared `build_cors_layer_from_origins` now also allows `x-pjs-api-key` and exposes `retry-after`, `x-ratelimit-*` and `x-total-count`; the fail-closed origin rules are unchanged.

## Deviations
none.
