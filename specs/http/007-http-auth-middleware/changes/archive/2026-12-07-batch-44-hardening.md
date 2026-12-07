---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[007-http-auth-middleware/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #825, #847, #848, #849, #869, #870, #876. Merged on 2026-12-07 into [[007-http-auth-middleware/spec|spec]].

## ADDED
- FR-009 One request flow: both auth layers use one service and one Bearer extractor: scheme compared case-insensitively, token trimmed of ASCII whitespace.
- FR-010 Every auth `401` carries `WWW-Authenticate: Bearer`; the body is unchanged.
- FR-011 Both `*_with_auth` router constructors accept any layer meeting axum's `Router::layer` bounds (`ApiKeyAuthLayer`, `JwtAuthLayer<V>`, custom), placed on protected routes only; health and metrics stay public.

## MODIFIED
- FR-002. The API-key HMAC key is held in `Zeroizing<[u8; 32]>` and moved, not copied.
- FR-008. Was: `from_seed(algorithm, seed)` with an unsized seed. Now: `from_seed(algorithm, &[u8; 32])`; a JSON array is `InvalidJwk(NotJson)`; `MlDsaVerifier` reads time from a `TimeProvider` (default system clock, `with_time_provider`).

> [!warning]
> FR-011 lets a classical `JsonWebTokenVerifier` (RS/PS/ES/EdDSA) be mounted; that post-quantum gap is tracked by #820.

## Deviations
none.
