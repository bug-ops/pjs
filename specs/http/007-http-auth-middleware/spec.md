---
aliases:
  - HTTP Authentication Middleware
  - Spec 007
tags:
  - sdd
  - spec
  - http
  - security
created: 2026-04-28
status: implemented
priority: P3
issue: "#135"
pr: "#205"
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
code:
  - crates/pjs-core/src/infrastructure/http/auth.rs
  - crates/pjs-core/src/infrastructure/http/axum_adapter.rs
  - crates/pjs-core/src/infrastructure/http/mod.rs
  - crates/pjs-core/tests/http_middleware_tests.rs
  - crates/pjs-core/Cargo.toml
  - crates/pjs-core/src/infrastructure/http/auth/ml_dsa.rs
  - crates/pjs-core/src/infrastructure/http/auth/ml_dsa/jose.rs
  - crates/pjs-core/tests/http_auth_ml_dsa_acceptance.rs
  - crates/pjs-core/tests/http_auth_ml_dsa_rfc_vector_acceptance.rs
verified: 2026-12-15
---

# Spec 007: HTTP Authentication Middleware for PJS Endpoints

> [!info] Verification (2026-11-15)
> **State: implemented.** API-key, JWT and ML-DSA authentication with per-principal session ownership and key rotation (#820, #824, #834).
>
> Evidence: issue #135 closed 2026-04-28 (CHANGELOG "closes #135"); PRs #205 (`1f1f90e`, `ApiKeyAuthLayer` + `JwtAuthLayer`), #212 (`b392632`, fixes + tests), #221 (`2f38c2a`, factory integration tests). Code: `infrastructure/http/auth.rs` (`ApiKeyConfig`, `ApiKeyAuthLayer`, `ApiKeyAuthService`, `AuthConfigError`; under `http-auth-jwt`: `JwtConfig`, `JwtAuthLayer<C>`, `JwtAuthService`). Factories in `axum_adapter.rs`: `create_pjs_router_with_auth`, `create_pjs_router_with_rate_limit_and_auth`; both re-exported from `infrastructure::http`. The stale "TODO: Implement authentication" comment was removed (CHANGELOG, "Removed stale TODO comments").
>
> Drift from original spec:
> - Constant-time comparison is stronger than specified: keys are HMAC-SHA256-tagged with a per-process random `hmac_key` (`getrandom`), all 32-byte tags compared with `subtle::ConstantTimeEq`, full list always scanned (no length or key-index leak). Raw keys are not retained.
> - `ApiKeyAuthLayer::new(ApiKeyConfig)` replaces the spec's `new(Arc<str>)`; keys are named per principal (FR-012).
> - 401 body is `{"error":"Unauthorized"}` (capital U), `Content-Type: application/json`.
> - Router factories accept any layer (FR-011); `create_pjs_router` signature unchanged (met).
> - JWT: `JwtAuthLayer` validates `Authorization: Bearer` only (`X-PJS-API-Key` not accepted).
> - `OPTIONS` requests bypass auth (CORS preflight); not in the original spec.
> - Auth wraps only the protected sub-router, so `/pjs/health` (and `/metrics` under `metrics`) stay public.

**Type**: enhancement | **Priority**: P3 | **Status**: implemented

## Functional requirements

### FR-001: Ready-to-use auth middleware layerable onto the router
Status: done (`ApiKeyAuthLayer` via `create_pjs_router_with_auth`).

### FR-002: Static API-key middleware
The layer shall read `Authorization: Bearer <token>` (first) or `X-PJS-API-Key: <token>`, trim ASCII whitespace, compare in constant time (the HMAC key is held in `Zeroizing<[u8; 32]>`, #825), and answer `401` with JSON `{"error":"Unauthorized"}` on missing or non-matching token.
Status: done. Tests in `auth.rs`: `valid_bearer_token_returns_200`, `valid_x_pjs_api_key_returns_200`, `wrong_token_returns_401`, `missing_header_returns_401`, `options_bypasses_auth`, `api_key_token_bearer_preferred_over_x_pjs`.

### FR-003: Pluggable bearer-token middleware (`JwtAuthLayer<V: TokenVerifier>`)
`JwtAuthLayer<V: TokenVerifier>` (compiled with `http-server`) shall verify `Authorization: Bearer <token>` through the open `TokenVerifier` trait and reject with 401 and the generic body; `OPTIONS` bypasses it. On success it inserts the caller's `Principal` into the request extensions.
The `jsonwebtoken` adapter `JsonWebTokenVerifier<C>` (feature `http-auth-jwt`, `aws_lc_rs` backend) requires a valid `sub` (read beside `C`, which stays enforced and may declare `sub` itself) and reads `iss`. `new(key, validation)` and `with_rotating_keys` refuse every non-HMAC algorithm (RS, PS, ES, EdDSA), alone or mixed with HS entries, with `ClassicalAlgorithm(alg)`; the error text points to `MlDsaVerifier` or a custom `TokenVerifier`. There is no opt-in: `AlgorithmPolicy`, `new_with_policy` and `with_rotating_keys_and_policy` are removed (#903). It still returns `NoCryptoProvider` and `HmacSecretTooShort` (HS256 32 bytes, HS384 48, HS512 64; #817), the latter also checked per selected key at verification.
Status: done.

### FR-007: `TokenVerifier` trait
`TokenVerifier::verify(&self, token) -> Result<TokenSubject, TokenRejected>`; `Ok` only for an authentic, currently valid token with a valid subject, and it must not panic on any input (#824).
Security note: HMAC algorithms with a long enough secret and `MlDsaVerifier` (FR-008) are post-quantum safe. Classical algorithms are always refused by `JsonWebTokenVerifier`; a deployment that needs one writes its own `TokenVerifier` (#903).
Status: done.

### FR-008: ML-DSA token verifier and issuer (RFC 9964, feature `http-auth-ml-dsa`)
The feature `http-auth-ml-dsa = ["http-server", "dep:aws-lc-rs", "dep:base64", "dep:zeroize"]` (module `auth::ml_dsa`, FIPS 204 through `aws-lc-rs`, no `ring`; #811) shall provide:

- `MlDsaAlgorithm { MlDsa44, MlDsa65, MlDsa87 }` with `jose_name()` returning `ML-DSA-44`, `ML-DSA-65` or `ML-DSA-87`.
- `MlDsaPublicKey::new(algorithm, bytes)`: accepts the raw FIPS 204 encoding (exact length for the level) or a canonical DER SubjectPublicKeyInfo; any other input, including an SPKI with trailing bytes (re-encoding differs), yields `MlDsaKeyError::InvalidPublicKey`. `as_bytes()` always returns the raw encoding. `MlDsaPublicKey::from_jwk` imports an AKP JWK.
- `MlDsaSigningKey` (no `Clone`, redacted `Debug`): `generate(algorithm)`, `from_seed(algorithm, &[u8; 32])`, `from_jwk` (private AKP JWK, seed in `priv` decoded into a zeroizing buffer), `public_key()`, `algorithm()`, `sign(&claims) -> Result<String, MlDsaSignError>` producing a compact JWS (`{"alg":"ML-DSA-xx"}` header, pure ML-DSA, empty context).
- `MlDsaVerifier: TokenVerifier` built by `MlDsaVerifier::new(key)` with `with_issuer`, `with_audience`, `with_leeway` (default leeway 60 s) and `with_time_provider` (default system clock, #848).
- AKP JWK import: `kty` `AKP`, `alg` one of the three names, `pub` and `priv` as unpadded base64url; `use`, when present, must be `sig`; a public JWK carrying `priv`, a missing member, an unknown `alg`, bad base64, unparsable JSON or a JSON array (`NotJson`, #876) yields `MlDsaKeyError::InvalidJwk(JwkProblem)`; a private JWK whose `pub` does not match the seed yields `MlDsaKeyError::PublicKeyMismatch`.
- Errors: `MlDsaKeyError { InvalidPublicKey { algorithm }, InvalidSeed { algorithm }, InvalidJwk(JwkProblem), PublicKeyMismatch, KeyGeneration }` (the last for an RNG or provider failure; `Clone + Copy + PartialEq + Eq`), `MlDsaSignError { ClaimsSerialize, ClaimsNotObject, Signing }`, `JwkProblem { NotJson, WrongKty, UnknownAlg, MissingPub, MissingPriv, PrivateInPublicJwk, WrongUse, BadBase64 }`.

WHEN `MlDsaVerifier::verify` receives a token THE SYSTEM SHALL accept it only if: it is a compact JWS of three canonical unpadded base64url segments of at most 16 KiB; the header `alg` equals the key's level exactly (no negotiation; `none`, `HS*` and other ML-DSA levels are refused), has no `crit`, `jwk` and `jku` are ignored and `kid` selects the key (FR-013); a valid `sub` is required; the signature verifies before the payload is parsed; claims have no duplicates, `exp` is present and not past (with leeway), `nbf` is not in the future, `iss` and `aud` match when configured. Time arithmetic saturates (no panic on extreme values). Every failure yields the same `TokenRejected` and 401.
Status: done. Tests: `tests/http_auth_ml_dsa_acceptance.rs` (43), `tests/http_auth_ml_dsa_rfc_vector_acceptance.rs`, unit tests in `auth/ml_dsa.rs` and `auth/ml_dsa/jose.rs`; interop with `jose` was checked by a scratch probe, not by a committed fixture.

### FR-004: Tower `Layer` composable with rate limit and tracing
Status: done. `ApiKeyAuthLayer: Clone + Layer<S>`; `create_pjs_router_with_rate_limit_and_auth` puts rate limit outside auth (documented trade-off: unauthenticated floods consume rate-limit quota).

### FR-005: Optional auth parameter without breaking `create_pjs_router`
Status: done via separate factories.

### FR-006: `/pjs/health` stays unauthenticated
Status: done (public sub-router merged without the auth layer; covered by `tests/http_middleware_tests.rs`).

### FR-009: One request flow and Bearer extractor

Both auth layers shall use one service (sealed `Authenticate`) and one Bearer extractor: the scheme is compared case-insensitively and the token trimmed of ASCII whitespace (#849).

### FR-010: Challenge on 401

Every auth `401` shall carry `WWW-Authenticate: Bearer`; the body is unchanged (#869).

### FR-011: Any layer on the router constructors

Both `*_with_auth` router constructors shall accept any layer meeting axum's `Router::layer` bounds, placed on protected routes only; health and metrics stay public (#870).

> [!warning]
> Classical JWT algorithms are always refused by `JsonWebTokenVerifier`; there is no opt-in (#903).

### FR-012: Principals and session ownership

`ApiKeyConfig::new(impl IntoIterator<Item = (PrincipalName, &str)>)`: one name may own several keys (rotation). Errors: `EmptyKeyList`, `EmptyKey`, `WhitespaceInKey`, `DuplicateKey` (same secret twice), `RngFailure`. The matched principal is selected in constant time (full scan, no early exit). Both auth layers insert a `Principal` into the request extensions; sessions are owned by it ([[053-stream-session-aggregate/spec|053]] FR-013) and only an equal principal may access them ([[060-http-rest-api/spec|060]]). An absent extension means `Anonymous` (#824).

### FR-013: Key sets and rotation

`KeyId` is 1..=128 bytes of visible ASCII. `KeySet<K>` is `single(key)` (matches every token) or `with_ids(entries)` (1..=32 keys, unique ids, one key family, else `MixedFamilies`); a named set needs an exact header `kid`, with no trial verification. `KeyRotation<K>::replace` swaps the set at run time and refuses a different family, keeping the old set. `JsonWebTokenVerifier::with_rotating_keys[_and_policy]` checks the family against every allowed algorithm; `MlDsaVerifier::with_rotating_keys` uses AKP JWK Sets from `KeySet::from_jwks` (at most 256 KiB, `kid` required), and the header `alg` must equal the selected key's level. Fetching a remote JWKS is outside the crate (#834).

## Non-functional requirements

- Constant-time comparison: met (`subtle::ConstantTimeEq`, HMAC tags).
- No heap allocation for token comparison: token is borrowed from the header; each check allocates nothing beyond the HMAC state [NEEDS CLARIFICATION: not benchmarked].
- `aws-lc-rs`, `base64` and `zeroize` only with `http-auth-ml-dsa`: met; `cargo tree -i ring --workspace --all-features --target all` matches no package.
- `jsonwebtoken` only with `http-auth-jwt`: met (`http-auth-jwt = ["http-server", "dep:jsonwebtoken"]`); `TokenVerifier` and the layer need no extra dependency.
- `Clone`: met.

## Open questions

- No committed cross-implementation fixture (jose-signed token) for ML-DSA [NEEDS CLARIFICATION: add or accept the scratch probe].
- `ApiKeyAuthService::Future` is a boxed `dyn Future` per request.

## See Also

- `crates/pjs-core/src/infrastructure/http/auth.rs` module docs (security design)
- [[009-realtime-metrics-observability/spec|009]] (`/metrics` is public and unauthenticated)
