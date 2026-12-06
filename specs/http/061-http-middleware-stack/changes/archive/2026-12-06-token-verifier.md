---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[061-http-middleware-stack/spec|spec]]"
  - "[[007-http-auth-middleware/spec|007]]"
---

# Delta: token-verifier

Issue #804. Merged into [[061-http-middleware-stack/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-007: `JwtAuthLayer<V: TokenVerifier>` validates `Authorization: Bearer <token>` through the open `TokenVerifier` trait (compiled with `http-server`); the `jsonwebtoken` adapter `JsonWebTokenVerifier<C>` is behind `http-auth-jwt`. Failure returns the same 401 body, `OPTIONS` passes, claims are discarded. It is still not accepted by `create_pjs_router_with_auth*`.
- Data Model: `JwtConfig { decoding_key, validation }` is removed; `TokenVerifier`, `TokenRejected` and `JsonWebTokenVerifier` are added (details in the 007 delta).

## Deviations
none.
