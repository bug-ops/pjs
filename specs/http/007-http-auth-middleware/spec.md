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
status: partial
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
verified: 2026-12-07
---

# Spec 007: HTTP Authentication Middleware for PJS Endpoints

> [!info] Verification (2026-11-15)
> **State: partial.** API-key auth is fully implemented; JWT layer exists but diverges from the spec (claims discarded, no router factory accepts it, no tests).
>
> Evidence: issue #135 closed 2026-04-28 (CHANGELOG "closes #135"); PRs #205 (`1f1f90e`, `ApiKeyAuthLayer` + `JwtAuthLayer`), #212 (`b392632`, fixes + tests), #221 (`2f38c2a`, factory integration tests). Code: `infrastructure/http/auth.rs` (`ApiKeyConfig`, `ApiKeyAuthLayer`, `ApiKeyAuthService`, `AuthConfigError`; under `http-auth-jwt`: `JwtConfig`, `JwtAuthLayer<C>`, `JwtAuthService`). Factories in `axum_adapter.rs`: `create_pjs_router_with_auth`, `create_pjs_router_with_rate_limit_and_auth`; both re-exported from `infrastructure::http`. The stale "TODO: Implement authentication" comment was removed (CHANGELOG, "Removed stale TODO comments").
>
> Drift from original spec:
> - Constant-time comparison is stronger than specified: keys are HMAC-SHA256-tagged with a per-process random `hmac_key` (`getrandom`), all 32-byte tags compared with `subtle::ConstantTimeEq`, full list always scanned (no length or key-index leak). Raw keys are not retained.
> - `ApiKeyAuthLayer::new(ApiKeyConfig)` replaces the spec's `new(Arc<str>)`; `ApiKeyConfig::new(&[&str])` rejects an empty list and any key containing ASCII whitespace.
> - 401 body is `{"error":"Unauthorized"}` (capital U), `Content-Type: application/json`.
> - Router factories take the concrete `ApiKeyAuthLayer`, not `impl Layer<...>`; custom/JWT layers must be applied by the caller on their own router. `create_pjs_router` signature unchanged (met).
> - JWT: `JwtAuthLayer` validates `Authorization: Bearer` only (`X-PJS-API-Key` not accepted) and discards decoded claims; it does not forward them as request extensions.
> - `OPTIONS` requests bypass auth (CORS preflight); not in the original spec.
> - Auth wraps only the protected sub-router, so `/pjs/health` (and `/metrics` under `metrics`) stay public.

**Type**: enhancement | **Priority**: P3 | **Status**: partial

## Functional requirements

### FR-001: Ready-to-use auth middleware layerable onto the router
Status: done (`ApiKeyAuthLayer` via `create_pjs_router_with_auth`).

### FR-002: Static API-key middleware
The layer shall read `Authorization: Bearer <token>` (first) or `X-PJS-API-Key: <token>`, trim ASCII whitespace, compare in constant time (the HMAC key is held in `Zeroizing<[u8; 32]>`, #825), and answer `401` with JSON `{"error":"Unauthorized"}` on missing or non-matching token.
Status: done. Tests in `auth.rs`: `valid_bearer_token_returns_200`, `valid_x_pjs_api_key_returns_200`, `wrong_token_returns_401`, `missing_header_returns_401`, `options_bypasses_auth`, `extract_token_bearer_preferred_over_x_pjs`.

### FR-003: Pluggable bearer-token middleware (`JwtAuthLayer<V: TokenVerifier>`)
`JwtAuthLayer<V: TokenVerifier>` (compiled with `http-server`) shall verify `Authorization: Bearer <token>` through the open `TokenVerifier` trait and reject with 401 and the generic body; `OPTIONS` bypasses it. The `jsonwebtoken` adapter `JsonWebTokenVerifier<C>::new(DecodingKey, Validation) -> Result<Self, JsonWebTokenVerifierError>` (feature `http-auth-jwt`; `jsonwebtoken` with the `aws_lc_rs` backend, no global provider install) returns `JsonWebTokenVerifierError::NoCryptoProvider` when `jsonwebtoken` has no process-default crypto provider, because verification would otherwise panic. It returns `JsonWebTokenVerifierError::HmacSecretTooShort { required_bytes, actual_bytes }` when the key is an HMAC secret shorter than RFC 7518 section 3.2 requires for the strongest HS algorithm in `validation.algorithms` (HS256 32 bytes, HS384 48, HS512 64; 32 when no algorithm is listed; #817). `Validation` supplied by the caller decides expiry, audience and algorithm. `JwtConfig` was removed (#804).
Status: partial. Verification, 401 and tests (a custom verifier accepts and rejects, the `OPTIONS` bypass, HS256 through the adapter, the HMAC minimums) are done; forwarding claims as request extensions is open (claims are discarded).

### FR-007: `TokenVerifier` trait
`pub trait TokenVerifier: Send + Sync + 'static { fn verify(&self, token: &str) -> Result<(), TokenRejected>; }`. `verify` receives the raw Bearer value as UTF-8; `Err` yields 401 with `{"error":"Unauthorized"}`.
Security note (module doc): HS256, HS384 and HS512 with a secret of at least 32, 48 and 64 bytes respectively (enforced by `JsonWebTokenVerifier::new`) are symmetric and post-quantum safe; RS, PS, ES and EdDSA are classical-only. The post-quantum alternative is `MlDsaVerifier` (FR-008). The classical algorithms stay selectable through the caller's `Validation`.
Status: done.

### FR-008: ML-DSA token verifier and issuer (RFC 9964, feature `http-auth-ml-dsa`)
The feature `http-auth-ml-dsa = ["http-server", "dep:aws-lc-rs", "dep:base64", "dep:zeroize"]` (module `auth::ml_dsa`, FIPS 204 through `aws-lc-rs`, no `ring`; #811) shall provide:

- `MlDsaAlgorithm { MlDsa44, MlDsa65, MlDsa87 }` with `jose_name()` returning `ML-DSA-44`, `ML-DSA-65` or `ML-DSA-87`.
- `MlDsaPublicKey::new(algorithm, bytes)`: accepts the raw FIPS 204 encoding (exact length for the level) or a canonical DER SubjectPublicKeyInfo; any other input, including an SPKI with trailing bytes (re-encoding differs), yields `MlDsaKeyError::InvalidPublicKey`. `as_bytes()` always returns the raw encoding. `MlDsaPublicKey::from_jwk` imports an AKP JWK.
- `MlDsaSigningKey` (no `Clone`, redacted `Debug`): `generate(algorithm)`, `from_seed(algorithm, &[u8; 32])`, `from_jwk` (private AKP JWK, seed in `priv` decoded into a zeroizing buffer), `public_key()`, `algorithm()`, `sign(&claims) -> Result<String, MlDsaSignError>` producing a compact JWS (`{"alg":"ML-DSA-xx"}` header, pure ML-DSA, empty context).
- `MlDsaVerifier: TokenVerifier` built by `MlDsaVerifier::new(key)` with `with_issuer`, `with_audience`, `with_leeway` (default leeway 60 s) and `with_time_provider` (default system clock, #848).
- AKP JWK import: `kty` `AKP`, `alg` one of the three names, `pub` and `priv` as unpadded base64url; `use`, when present, must be `sig`; a public JWK carrying `priv`, a missing member, an unknown `alg`, bad base64, unparsable JSON or a JSON array (`NotJson`, #876) yields `MlDsaKeyError::InvalidJwk(JwkProblem)`; a private JWK whose `pub` does not match the seed yields `MlDsaKeyError::PublicKeyMismatch`.
- Errors: `MlDsaKeyError { InvalidPublicKey { algorithm }, InvalidSeed { algorithm }, InvalidJwk(JwkProblem), PublicKeyMismatch, KeyGeneration }` (the last for an RNG or provider failure; `Clone + Copy + PartialEq + Eq`), `MlDsaSignError { ClaimsSerialize, ClaimsNotObject, Signing }`, `JwkProblem { NotJson, WrongKty, UnknownAlg, MissingPub, MissingPriv, PrivateInPublicJwk, WrongUse, BadBase64 }`.

WHEN `MlDsaVerifier::verify` receives a token THE SYSTEM SHALL accept it only if: it is a compact JWS of three canonical unpadded base64url segments of at most 16 KiB; the header `alg` equals the key's level exactly (no negotiation; `none`, `HS*` and other ML-DSA levels are refused), has no `crit`, and `jwk`, `jku` and `kid` are ignored (the key is fixed); the signature verifies before the payload is parsed; claims have no duplicates, `exp` is present and not past (with leeway), `nbf` is not in the future, `iss` and `aud` match when configured. Time arithmetic saturates (no panic on extreme values). Every failure yields the same `TokenRejected` and 401.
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
> A classical `JsonWebTokenVerifier` (RS, PS, ES, EdDSA) can be mounted this way; that post-quantum gap is tracked by #820.

## Non-functional requirements

- Constant-time comparison: met (`subtle::ConstantTimeEq`, HMAC tags).
- No heap allocation for token comparison: token is borrowed from the header; each check allocates nothing beyond the HMAC state [NEEDS CLARIFICATION: not benchmarked].
- `aws-lc-rs`, `base64` and `zeroize` only with `http-auth-ml-dsa`: met; `cargo tree -i ring --workspace --all-features --target all` matches no package.
- `jsonwebtoken` only with `http-auth-jwt`: met (`http-auth-jwt = ["http-server", "dep:jsonwebtoken"]`); `TokenVerifier` and the layer need no extra dependency.
- `Clone`: met.

## Open questions

- Should factories accept a generic `Layer` so `JwtAuthLayer` can be used with `create_pjs_router_with_auth`?
- Claims forwarding for JWT.
- `JsonWebTokenVerifier` still accepts RS*, PS*, ES* and EdDSA (classical); a PQC risk issue is proposed in the batch review (security F1).
- No committed cross-implementation fixture (jose-signed token) for ML-DSA [NEEDS CLARIFICATION: add or accept the scratch probe].
- `ApiKeyAuthService::Future` is a boxed `dyn Future` per request.

## See Also

- `crates/pjs-core/src/infrastructure/http/auth.rs` module docs (security design)
- [[009-realtime-metrics-observability/spec|009]] (`/metrics` is public and unauthenticated)
