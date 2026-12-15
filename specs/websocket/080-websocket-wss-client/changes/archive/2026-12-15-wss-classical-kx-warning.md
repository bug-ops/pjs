---
tags:
  - sdd
  - delta
created: 2026-12-15
status: merged
related:
  - "[[080-websocket-wss-client/spec|spec]]"
---

# Delta: wss-classical-kx-warning

Issue #963. Merged on 2026-12-15 into [[080-websocket-wss-client/spec|spec]].

## MODIFIED
- FR-004. Was: `PreferPostQuantum` accepts classical groups silently. Now: after the connection completes the WebSocket upgrade the client logs `warn` (negotiated `NamedGroup` only) when the group is not an ML-KEM hybrid; `RequirePostQuantum` and connection behaviour are unchanged; a failed upgrade logs nothing.
- NFR-SEC-002. Was: classical fallback happens without notice. Now: it is reported by the `warn` log after a successful upgrade; classical public-PKI certificates are tracked in #967.
