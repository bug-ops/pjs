---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
related:
  - "[[080-websocket-wss-client/spec|spec]]"
---

# Delta: wss-classical-kx-warning-after-tls

Issue #969. Merged on 2026-12-25 into [[080-websocket-wss-client/spec|spec]].

## MODIFIED
- FR-004, NFR-SEC-002. Was: the classical-fallback `warn` is logged only after a successful WebSocket upgrade. Now: the client performs TCP, TLS and upgrade itself and logs it right after the TLS handshake, so it also covers a refused or stalled upgrade; one `connect_timeout` still covers all steps.
