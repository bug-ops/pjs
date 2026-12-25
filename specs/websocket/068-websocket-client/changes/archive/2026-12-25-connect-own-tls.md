---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
related:
  - "[[068-websocket-client/spec|spec]]"
---

# Delta: connect-own-tls

Issue #969. Merged on 2026-12-25 into [[068-websocket-client/spec|spec]].

## MODIFIED
- FR-002 Connect. Was: the socket is opened with `connect_async_tls_with_config`. Now: the client performs TCP and TLS itself and upgrades with `client_async_with_config`; see spec 080.
