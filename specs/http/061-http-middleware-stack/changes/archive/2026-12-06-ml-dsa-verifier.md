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

# Delta: ml-dsa-verifier

Issues #811, #817. Merged into [[061-http-middleware-stack/spec|spec]] on 2026-12-06.

## MODIFIED
- Data Model export list: `NoCryptoProvider` replaced by `JsonWebTokenVerifierError { NoCryptoProvider, HmacSecretTooShort }`; with `http-auth-ml-dsa` the ML-DSA types are exported from `auth`.
- FR-007: `MlDsaVerifier` is an alternative `TokenVerifier`.

## Deviations
none.
