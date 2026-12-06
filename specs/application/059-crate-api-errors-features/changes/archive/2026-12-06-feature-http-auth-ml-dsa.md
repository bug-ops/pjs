---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[059-crate-api-errors-features/spec|spec]]"
---

# Delta: feature-http-auth-ml-dsa

Issues #811, #816. Merged into [[059-crate-api-errors-features/spec|spec]] on 2026-12-06.

## ADDED
- FR-008 feature table row `http-auth-ml-dsa`.

## Deviations
none. Also: the `float_roundtrip` test target now builds without the WebSocket features (cfg `all(float-roundtrip, any(websocket-client, websocket-server))`, #816); `cargo hack check --each-feature --tests` covers 16 combinations.
