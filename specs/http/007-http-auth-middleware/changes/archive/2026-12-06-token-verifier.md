---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[007-http-auth-middleware/spec|spec]]"
  - "[[061-http-middleware-stack/spec|061]]"
---

# Delta: token-verifier

Issue #804. Follow-up F3 tracks a post-quantum (ML-DSA) verifier. Merged into [[007-http-auth-middleware/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-003 Optional JWT middleware: `JwtAuthLayer<V: TokenVerifier>` is generic over an open trait and is compiled with `http-server`. The `jsonwebtoken` adapter `JsonWebTokenVerifier<C>::new(DecodingKey, Validation)` is compiled with `http-auth-jwt`. `JwtConfig` is removed. Claims are still discarded, so the claims-forwarding gap stays open.
- NFR "`jsonwebtoken` only with `http-auth-jwt`": still met (only the adapter needs it).

## ADDED
- FR-007 `TokenVerifier`: `pub trait TokenVerifier: Send + Sync + 'static { fn verify(&self, token: &str) -> Result<(), TokenRejected>; }`.
- Contracts: `verify` receives the raw Bearer value as UTF-8; `Err` yields `401` with the generic body `{"error":"Unauthorized"}`; `OPTIONS` bypasses the layer.
- Security note (module doc): HS256 with a secret of at least 256 bits is post-quantum safe; RS, PS, ES and EdDSA are classical-only. No dependency is added.
- Tests: a custom verifier accepts and rejects; the `OPTIONS` bypass; the existing HS256 cases go through the adapter. This closes the "no JWT tests" gap.

## Deviations
none.
