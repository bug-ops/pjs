---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[061-http-middleware-stack/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #825, #849, #868, #869, #870. Merged on 2026-12-07 into [[061-http-middleware-stack/spec|spec]].

## MODIFIED
- FR-004. The rate-limit headers and `Retry-After` are CORS-exposed.
- FR-006/FR-007. Shared Bearer extraction and service ([[007-http-auth-middleware/spec|007]] FR-009); `401` adds `WWW-Authenticate: Bearer`; the HMAC key is zeroized on drop.
- FR-007 status. Was: `JwtAuthLayer` is not accepted by the router constructors and must be applied manually. Now: accepted; it then sits inside CORS, security headers and rate limiting.

## Deviations
none.
