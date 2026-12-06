---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[007-http-auth-middleware/spec|spec]]"
  - "[[061-http-middleware-stack/spec|061]]"
  - "[[059-crate-api-errors-features/spec|059]]"
---

# Delta: ml-dsa-verifier

Issues #811, #817. Merged into [[007-http-auth-middleware/spec|spec]] on 2026-12-06.

## ADDED
- FR-008: ML-DSA (RFC 9964) `MlDsaVerifier`, `MlDsaSigningKey`, `MlDsaPublicKey` (raw or canonical SPKI), AKP JWK import, `MlDsaKeyError` (incl. `KeyGeneration`), `MlDsaSignError`, `JwkProblem`, behind `http-auth-ml-dsa`.

## MODIFIED
- FR-003: `JsonWebTokenVerifier::new` returns `JsonWebTokenVerifierError { NoCryptoProvider, HmacSecretTooShort { required_bytes, actual_bytes } }` (was `NoCryptoProvider`); HMAC minimums HS256 32, HS384 48, HS512 64 bytes, 32 when no algorithm is listed.
- FR-007: the ML-DSA verifier is no longer a follow-up; HS minimums stated in bytes.

## Deviations
- `MlDsaKeyError::KeyGeneration` added for RNG or provider failure in `generate`; `MlDsaKeyError` derives `Clone, Copy, PartialEq, Eq` (architect-approved).
- The all-zero ML-DSA-87 public key case was dropped: FIPS 204 defines no validity check beyond length.
- `MlDsaPublicKey::new` requires a canonical SPKI (trailing bytes rejected) after the security and critic findings.
