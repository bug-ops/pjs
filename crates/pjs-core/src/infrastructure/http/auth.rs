//! HTTP authentication middleware for PJS endpoints.
//!
//! This module provides Tower `Layer` implementations for API key and (optionally) JWT
//! authentication. Both layers mirror the boilerplate pattern of `RateLimitMiddleware`
//! in `middleware.rs` so that they compose cleanly with the existing middleware stack.
//!
//! # Security design
//!
//! ## API key comparison
//!
//! Raw API keys are never stored. At construction time each configured key is tagged with
//! HMAC-SHA256 using a per-process random `hmac_key`. During authentication the candidate
//! token is tagged with the same key and the resulting 32-byte digest is compared against
//! every stored tag using `ConstantTimeEq`.
//!
//! This design eliminates two side-channel classes:
//! - **Length leakage** — all tags are exactly 32 bytes regardless of original key length.
//! - **Key-index leakage** — the comparison always iterates the full tag list and accumulates
//!   results with bitwise OR; no early return is taken on a partial match.
//!
//! The unavoidable single bit — "any key matched vs. none matched" — leaks via the HTTP
//! response code (200 vs 401). This is acceptable per industry practice and inherent to
//! the protocol.
//!
//! ## CORS preflight
//!
//! `OPTIONS` requests bypass authentication unconditionally. Browsers do not attach
//! credentials on preflight (Fetch spec §3.7), so challenging them would silently break
//! every cross-origin `POST` from a browser client. The CORS layer is applied outside
//! both routers in `apply_common_layers`, providing belt-and-suspenders coverage.
//!
//! ## Token verification and post-quantum status
//!
//! [`JwtAuthLayer`] delegates signature checking to a [`TokenVerifier`], so the
//! signature scheme is replaceable and no `jsonwebtoken` type appears in the layer API.
//! The bundled `JsonWebTokenVerifier` adapter (feature `http-auth-jwt`) supports:
//!
//! - **HS256/HS384/HS512 with a secret of at least 256, 384 or 512 bits**: symmetric,
//!   post-quantum safe. A shorter secret is refused at construction.
//! - **RS\*, PS\*, ES\*, EdDSA**: classical-only, so a cryptographically relevant quantum
//!   computer could recover the issuer key and forge tokens.
//!
//! With feature `http-auth-ml-dsa`, `MlDsaVerifier` verifies ML-DSA (FIPS 204, RFC 9964)
//! tokens and `MlDsaSigningKey` issues them. This is the post-quantum choice when
//! asymmetric key distribution is required.
//!
//! # Feature gates
//!
//! The entire module is gated behind `#[cfg(feature = "http-server")]`.
//! `JsonWebTokenVerifier` is additionally gated behind `#[cfg(feature = "http-auth-jwt")]`,
//! and the ML-DSA types behind `#[cfg(feature = "http-auth-ml-dsa")]`.

#[cfg(feature = "http-server")]
mod inner {
    use axum::{
        body::Body,
        http::{Method, Request, Response, StatusCode, header},
    };
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    use std::{
        fmt,
        future::Future,
        pin::Pin,
        sync::Arc,
        task::{Context, Poll},
    };
    use subtle::ConstantTimeEq;
    use tower::{Layer, Service};

    type HmacSha256 = Hmac<Sha256>;

    // ── Error type ──────────────────────────────────────────────────────────────

    /// Errors that can occur when constructing an auth layer from a key list.
    #[derive(Debug, thiserror::Error)]
    pub enum AuthConfigError {
        /// Returned when the key list passed to the constructor is empty.
        #[error("API key list must not be empty")]
        EmptyKeyList,
        /// Returned when any key contains ASCII whitespace characters.
        ///
        /// Keys with leading or trailing whitespace are almost always a configuration
        /// error (copy-paste of a quoted value, trailing newline, etc.). Rejecting them
        /// at construction time prevents silent authentication failures later.
        #[error("API key must not contain whitespace")]
        WhitespaceInKey,
        /// Returned when the system RNG fails to seed the per-process HMAC key.
        #[error("failed to seed HMAC key from system RNG: {0}")]
        RngFailure(getrandom::Error),
    }

    // ── Internal state ───────────────────────────────────────────────────────────

    /// Shared, reference-counted state stored inside each cloned layer/service.
    struct ApiKeyState {
        /// Per-process random seed. Used only for tag derivation — never exported or logged.
        hmac_key: [u8; 32],
        /// Pre-computed 32-byte HMAC-SHA256 tags of every configured API key.
        ///
        /// Fixed width regardless of original key length, so comparison cannot leak
        /// length classes.
        tags: Vec<[u8; 32]>,
    }

    // ── ApiKeyConfig (held by callers, consumed by ApiKeyAuthLayer::new) ────────

    /// Configuration for [`ApiKeyAuthLayer`].
    ///
    /// Contains the pre-processed HMAC tags of all accepted API keys plus the
    /// per-process random seed used to derive those tags.
    ///
    /// # Examples
    ///
    /// ```rust,ignore
    /// use pjson_rs::infrastructure::http::auth::ApiKeyConfig;
    ///
    /// let config = ApiKeyConfig::new(&["secret-key-1", "secret-key-2"])?;
    /// let layer = ApiKeyAuthLayer::new(config);
    /// ```
    pub struct ApiKeyConfig {
        /// HMAC-SHA256 tags of all configured API keys.
        pub(crate) keys: Vec<[u8; 32]>,
        /// Per-process seed used to derive tags. Never exported.
        pub(crate) hmac_key: [u8; 32],
    }

    impl ApiKeyConfig {
        /// Construct from a slice of raw API key strings.
        ///
        /// # Errors
        ///
        /// - [`AuthConfigError::EmptyKeyList`] — `raw_keys` is empty.
        /// - [`AuthConfigError::WhitespaceInKey`] — any key contains ASCII whitespace.
        /// - [`AuthConfigError::RngFailure`] — the system RNG could not generate the HMAC seed.
        pub fn new(raw_keys: &[&str]) -> Result<Self, AuthConfigError> {
            if raw_keys.is_empty() {
                return Err(AuthConfigError::EmptyKeyList);
            }
            if raw_keys
                .iter()
                .any(|k| k.bytes().any(|b| b.is_ascii_whitespace()))
            {
                return Err(AuthConfigError::WhitespaceInKey);
            }

            let mut hmac_key = [0u8; 32];
            getrandom::fill(&mut hmac_key).map_err(AuthConfigError::RngFailure)?;

            let keys = raw_keys
                .iter()
                .map(|k| hmac_tag(&hmac_key, k.as_bytes()))
                .collect();
            Ok(Self { keys, hmac_key })
        }
    }

    impl fmt::Debug for ApiKeyConfig {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("ApiKeyConfig")
                .field("keys", &format!("[{} redacted tags]", self.keys.len()))
                .field("hmac_key", &"[redacted]")
                .finish()
        }
    }

    // ── Layer ────────────────────────────────────────────────────────────────────

    /// Tower [`Layer`] that enforces API key authentication on every non-OPTIONS request.
    ///
    /// Wrap only the routes that need protection. Public routes (e.g. `/pjs/health`)
    /// should live in a separate router that is merged **without** this layer:
    ///
    /// ```rust,ignore
    /// let protected = protected_routes().layer(ApiKeyAuthLayer::new(config));
    /// let router = Router::new()
    ///     .merge(public_routes())
    ///     .merge(protected)
    ///     .layer(apply_common_layers());
    /// ```
    ///
    /// Authentication accepts tokens from two header sources (first match wins):
    /// 1. `Authorization: Bearer <token>`
    /// 2. `X-PJS-API-Key: <token>`
    ///
    /// On failure the layer returns `401 Unauthorized` with a JSON body
    /// `{"error":"Unauthorized"}`.
    #[derive(Clone)]
    pub struct ApiKeyAuthLayer {
        inner: Arc<ApiKeyState>,
    }

    impl ApiKeyAuthLayer {
        /// Construct from a pre-built [`ApiKeyConfig`].
        pub fn new(config: ApiKeyConfig) -> Self {
            Self {
                inner: Arc::new(ApiKeyState {
                    hmac_key: config.hmac_key,
                    tags: config.keys,
                }),
            }
        }
    }

    impl<S> Layer<S> for ApiKeyAuthLayer {
        type Service = ApiKeyAuthService<S>;

        fn layer(&self, inner: S) -> Self::Service {
            ApiKeyAuthService {
                inner,
                state: self.inner.clone(),
            }
        }
    }

    // ── Service ───────────────────────────────────────────────────────────────────

    /// The [`Service`] produced by [`ApiKeyAuthLayer`].
    #[derive(Clone)]
    pub struct ApiKeyAuthService<S> {
        inner: S,
        state: Arc<ApiKeyState>,
    }

    impl<S> Service<Request<Body>> for ApiKeyAuthService<S>
    where
        S: Service<Request<Body>, Response = Response<Body>> + Clone + Send + 'static,
        S::Future: Send + 'static,
    {
        type Response = Response<Body>;
        type Error = S::Error;
        type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

        fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            self.inner.poll_ready(cx)
        }

        fn call(&mut self, req: Request<Body>) -> Self::Future {
            // CORS preflight bypass: browsers do not send Authorization on OPTIONS
            // (Fetch spec §3.7). Even with CORS layered outside auth, this is a
            // defensive bypass for direct OPTIONS hits and non-browser preflight.
            if req.method() == Method::OPTIONS {
                let fut = self.inner.call(req);
                return Box::pin(fut);
            }

            let state = self.state.clone();
            let mut inner = self.inner.clone();

            Box::pin(async move {
                match extract_token(&req) {
                    Some(candidate) if matches_any(&state, candidate) => inner.call(req).await,
                    _ => Ok(unauthorized_response()),
                }
            })
        }
    }

    // ── Helpers ───────────────────────────────────────────────────────────────────

    /// Compute an HMAC-SHA256 tag for `data` under `key`.
    #[expect(
        clippy::expect_used,
        reason = "HMAC accepts keys of any length, so new_from_slice cannot fail"
    )]
    fn hmac_tag(key: &[u8; 32], data: &[u8]) -> [u8; 32] {
        let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
        mac.update(data);
        mac.finalize().into_bytes().into()
    }

    /// Constant-time membership test.
    ///
    /// Tags the candidate with the stored HMAC key and compares against every stored tag
    /// using `ConstantTimeEq`. The full list is always iterated — no early return —
    /// and results are accumulated with bitwise OR to prevent timing-based key-index
    /// discovery.
    fn matches_any(state: &ApiKeyState, candidate: &[u8]) -> bool {
        let candidate_tag = hmac_tag(&state.hmac_key, candidate);
        let mut acc: u8 = 0;
        for tag in &state.tags {
            // Both sides are 32-byte arrays; no length branch, no length leakage.
            acc |= tag.ct_eq(&candidate_tag).unwrap_u8();
        }
        // Single branch on the aggregate result — leaks only the unavoidable
        // "any match vs. no match" bit, which is inherent to the 200/401 response split.
        acc == 1
    }

    /// Extract the bearer token or API key from the request headers.
    ///
    /// Returns a borrow of the raw bytes from the header value — no allocation on the
    /// hot path. Returns `None` when neither expected header is present or parseable.
    ///
    /// Header sources (first match wins):
    /// 1. `Authorization: Bearer <token>`
    /// 2. `X-PJS-API-Key: <token>`
    fn extract_token(req: &Request<Body>) -> Option<&[u8]> {
        if let Some(v) = req.headers().get(header::AUTHORIZATION)
            && let Some(stripped) = v.as_bytes().strip_prefix(b"Bearer ")
        {
            return Some(trim_ascii(stripped));
        }
        if let Some(v) = req.headers().get("x-pjs-api-key") {
            return Some(trim_ascii(v.as_bytes()));
        }
        None
    }

    /// Strip leading and trailing ASCII whitespace from a byte slice.
    fn trim_ascii(bytes: &[u8]) -> &[u8] {
        let start = bytes
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .unwrap_or(bytes.len());
        let end = bytes
            .iter()
            .rposition(|b| !b.is_ascii_whitespace())
            .map_or(start, |i| i + 1);
        &bytes[start..end]
    }

    /// Build a `401 Unauthorized` response with a JSON body.
    fn unauthorized_response() -> Response<Body> {
        let body = serde_json::json!({ "error": "Unauthorized" }).to_string();
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json"),
        );
        response
    }

    // ── Token verification port ───────────────────────────────────────────────────

    /// Marker error returned by a [`TokenVerifier`] when a token must not be accepted.
    ///
    /// It deliberately carries no detail: the layer maps every rejection to the same
    /// `401 Unauthorized` body, so verifier internals (key ids, expiry, signature
    /// errors) are never reflected to the client.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
    #[error("token rejected")]
    pub struct TokenRejected;

    /// Port through which [`JwtAuthLayer`] validates a Bearer token.
    ///
    /// The layer owns request handling (header extraction, `OPTIONS` bypass, the
    /// `401` response); an implementor owns the cryptography. This keeps the
    /// signature scheme replaceable, so an ML-DSA verifier (RFC 9964) can be added
    /// without changing the layer or its public API.
    ///
    /// # Contract
    ///
    /// - `token` is the raw value after `Bearer `, validated as UTF-8 by the caller.
    /// - Return `Ok(())` only for a token that is authentic and currently valid.
    /// - Verification runs on the request path: it must be synchronous, bounded in
    ///   time, and must not panic on attacker-controlled input.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::{TokenRejected, TokenVerifier};
    ///
    /// struct StaticToken(&'static str);
    ///
    /// impl TokenVerifier for StaticToken {
    ///     fn verify(&self, token: &str) -> Result<(), TokenRejected> {
    ///         if token == self.0 { Ok(()) } else { Err(TokenRejected) }
    ///     }
    /// }
    ///
    /// let verifier = StaticToken("opaque-token");
    /// assert_eq!(verifier.verify("opaque-token"), Ok(()));
    /// assert_eq!(verifier.verify("other"), Err(TokenRejected));
    /// ```
    pub trait TokenVerifier: Send + Sync + 'static {
        /// Verify `token`, returning [`TokenRejected`] when it must not be accepted.
        fn verify(&self, token: &str) -> Result<(), TokenRejected>;
    }

    // ── JWT layer ─────────────────────────────────────────────────────────────────

    /// Tower [`Layer`] that enforces Bearer token authentication through a
    /// [`TokenVerifier`].
    ///
    /// Only `Authorization: Bearer <token>` is checked; `X-PJS-API-Key` is not
    /// accepted. Any verifier failure, a missing header, or a non-UTF-8 token yields
    /// `401 Unauthorized` with `{"error":"Unauthorized"}`.
    ///
    /// `OPTIONS` requests are passed through without authentication (same as
    /// [`ApiKeyAuthLayer`]).
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::{JwtAuthLayer, TokenRejected, TokenVerifier};
    ///
    /// struct AllowAll;
    ///
    /// impl TokenVerifier for AllowAll {
    ///     fn verify(&self, _token: &str) -> Result<(), TokenRejected> {
    ///         Ok(())
    ///     }
    /// }
    ///
    /// let _layer = JwtAuthLayer::new(AllowAll);
    /// ```
    pub struct JwtAuthLayer<V> {
        verifier: Arc<V>,
    }

    impl<V> Clone for JwtAuthLayer<V> {
        fn clone(&self) -> Self {
            Self {
                verifier: self.verifier.clone(),
            }
        }
    }

    impl<V: TokenVerifier> JwtAuthLayer<V> {
        /// Construct a layer that validates Bearer tokens with `verifier`.
        pub fn new(verifier: V) -> Self {
            Self {
                verifier: Arc::new(verifier),
            }
        }
    }

    impl<S, V: TokenVerifier> Layer<S> for JwtAuthLayer<V> {
        type Service = JwtAuthService<S, V>;

        fn layer(&self, inner: S) -> Self::Service {
            JwtAuthService {
                inner,
                verifier: self.verifier.clone(),
            }
        }
    }

    /// The [`Service`] produced by [`JwtAuthLayer`].
    pub struct JwtAuthService<S, V> {
        inner: S,
        verifier: Arc<V>,
    }

    impl<S: Clone, V> Clone for JwtAuthService<S, V> {
        fn clone(&self) -> Self {
            Self {
                inner: self.inner.clone(),
                verifier: self.verifier.clone(),
            }
        }
    }

    impl<S, V> Service<Request<Body>> for JwtAuthService<S, V>
    where
        S: Service<Request<Body>, Response = Response<Body>> + Clone + Send + 'static,
        S::Future: Send + 'static,
        V: TokenVerifier,
    {
        type Response = Response<Body>;
        type Error = S::Error;
        type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

        fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            self.inner.poll_ready(cx)
        }

        fn call(&mut self, req: Request<Body>) -> Self::Future {
            // CORS preflight bypass — see ApiKeyAuthService for rationale.
            if req.method() == Method::OPTIONS {
                let fut = self.inner.call(req);
                return Box::pin(fut);
            }

            let verifier = self.verifier.clone();
            let mut inner = self.inner.clone();

            Box::pin(async move {
                let accepted = extract_bearer(&req)
                    .and_then(|token| std::str::from_utf8(token).ok())
                    .is_some_and(|token| verifier.verify(token).is_ok());
                if accepted {
                    inner.call(req).await
                } else {
                    Ok(unauthorized_response())
                }
            })
        }
    }

    /// Extract a Bearer token from the `Authorization` header.
    ///
    /// Returns borrowed bytes from the header value — no allocation.
    fn extract_bearer(req: &Request<Body>) -> Option<&[u8]> {
        req.headers()
            .get(header::AUTHORIZATION)?
            .as_bytes()
            .strip_prefix(b"Bearer ")
    }

    // ── jsonwebtoken adapter (feature-gated) ──────────────────────────────────────

    #[cfg(feature = "http-auth-jwt")]
    pub use jsonwebtoken_adapter::{JsonWebTokenVerifier, JsonWebTokenVerifierError};

    #[cfg(feature = "http-auth-jwt")]
    mod jsonwebtoken_adapter {
        use super::{TokenRejected, TokenVerifier};
        use jsonwebtoken::{
            Algorithm, AlgorithmFamily, DecodingKey, Validation, crypto::CryptoProvider,
        };
        use serde::de::DeserializeOwned;
        use std::{fmt, marker::PhantomData};

        /// Failure to construct a [`JsonWebTokenVerifier`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
        pub enum JsonWebTokenVerifierError {
            /// `jsonwebtoken` has no process-default crypto provider, so verification
            /// would panic.
            #[error(
                "jsonwebtoken has no default crypto provider; call \
                 jsonwebtoken::crypto::CryptoProvider::install_default() first"
            )]
            NoCryptoProvider,
            /// An HMAC secret is shorter than RFC 7518 section 3.2 requires.
            #[error("HMAC secret is {actual_bytes} bytes, at least {required_bytes} required")]
            HmacSecretTooShort {
                /// Minimum secret length for the strongest allowed HS algorithm.
                required_bytes: usize,
                /// Length of the supplied secret.
                actual_bytes: usize,
            },
        }

        /// [`TokenVerifier`] adapter over the `jsonwebtoken` crate.
        ///
        /// Claims type `C` must be [`DeserializeOwned`]; decoded claims are
        /// **discarded** — the adapter only validates the token. Callers configure the
        /// [`Validation`] (algorithm, issuer, audience, expiry) before passing it in.
        ///
        /// # Algorithm choice and post-quantum status
        ///
        /// - `HS256`/`HS384`/`HS512` with a secret of at least 256 bits is symmetric and
        ///   post-quantum safe. It is the recommended choice, and about 100x cheaper to
        ///   verify than RS256 — at 1 000 req/s or more RS256 saturates a CPU core.
        /// - `RS*`, `PS*`, `ES*` and `EdDSA` are classical-only: a cryptographically
        ///   relevant quantum computer can recover the issuer key from its public key
        ///   and forge tokens. Use them only when asymmetric key distribution is a hard
        ///   requirement, and prefer the post-quantum `MlDsaVerifier` (feature
        ///   `http-auth-ml-dsa`, RFC 9964) when the issuer can sign with ML-DSA.
        ///
        /// An HMAC secret shorter than RFC 7518 section 3.2 requires (32, 48 or 64 bytes
        /// for HS256, HS384 or HS512) is refused at construction.
        ///
        /// # Examples
        ///
        /// ```
        /// use jsonwebtoken::{Algorithm, DecodingKey, Validation};
        /// use pjson_rs::infrastructure::http::auth::{JsonWebTokenVerifier, JwtAuthLayer};
        /// use serde::Deserialize;
        ///
        /// #[derive(Deserialize)]
        /// struct Claims {
        ///     exp: u64,
        /// }
        ///
        /// let secret = b"a-secret-of-at-least-32-bytes!!!";
        /// let verifier = JsonWebTokenVerifier::<Claims>::new(
        ///     DecodingKey::from_secret(secret)?,
        ///     Validation::new(Algorithm::HS256),
        /// )?;
        /// let _layer = JwtAuthLayer::new(verifier);
        /// # Ok::<(), Box<dyn std::error::Error>>(())
        /// ```
        pub struct JsonWebTokenVerifier<C> {
            decoding_key: DecodingKey,
            validation: Validation,
            _claims: PhantomData<fn() -> C>,
        }

        impl<C> JsonWebTokenVerifier<C> {
            /// Construct from a decoding key and validation parameters.
            ///
            /// # Errors
            ///
            /// Returns [`JsonWebTokenVerifierError::NoCryptoProvider`] when `jsonwebtoken` has no process-default
            /// crypto provider. That happens when a downstream crate enables a second
            /// `jsonwebtoken` backend (for example `rust_crypto` next to `aws_lc_rs`);
            /// without a default, every token verification would panic. Call
            /// `jsonwebtoken::crypto::CryptoProvider::install_default()` first.
            ///
            /// Returns [`JsonWebTokenVerifierError::HmacSecretTooShort`] when the key is
            /// an HMAC secret shorter than the floor of `validation.algorithms`. The
            /// floor is set by the strictest allowed HS algorithm (HS256 32 bytes, HS384
            /// 48, HS512 64), so `[HS256, HS512]` needs 64 bytes. A list without any HS
            /// entry (empty, or only asymmetric algorithms) uses the HS256 floor of 32
            /// bytes; `jsonwebtoken` itself does not reject that pairing at construction,
            /// it only fails every token at verification. The length is that of the
            /// decoded secret, so a key from `DecodingKey::from_base64_secret` is
            /// measured after decoding.
            pub fn new(
                decoding_key: DecodingKey,
                validation: Validation,
            ) -> Result<Self, JsonWebTokenVerifierError> {
                if CryptoProvider::try_get_default().is_none() {
                    return Err(JsonWebTokenVerifierError::NoCryptoProvider);
                }
                if decoding_key.family() == AlgorithmFamily::Hmac
                    && let Ok(secret) = decoding_key.try_get_as_bytes()
                {
                    let required_bytes = hmac_minimum_bytes(&validation.algorithms);
                    if secret.len() < required_bytes {
                        return Err(JsonWebTokenVerifierError::HmacSecretTooShort {
                            required_bytes,
                            actual_bytes: secret.len(),
                        });
                    }
                }
                Ok(Self {
                    decoding_key,
                    validation,
                    _claims: PhantomData,
                })
            }
        }

        /// Strongest minimum over the allowed HMAC algorithms; 32 bytes when none is listed.
        fn hmac_minimum_bytes(algorithms: &[Algorithm]) -> usize {
            algorithms
                .iter()
                .filter_map(|algorithm| match algorithm {
                    Algorithm::HS256 => Some(32),
                    Algorithm::HS384 => Some(48),
                    Algorithm::HS512 => Some(64),
                    _ => None,
                })
                .max()
                .unwrap_or(32)
        }

        impl<C> fmt::Debug for JsonWebTokenVerifier<C> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct("JsonWebTokenVerifier")
                    .field("decoding_key", &"[redacted]")
                    .finish_non_exhaustive()
            }
        }

        impl<C: DeserializeOwned + 'static> TokenVerifier for JsonWebTokenVerifier<C> {
            fn verify(&self, token: &str) -> Result<(), TokenRejected> {
                jsonwebtoken::decode::<C>(token, &self.decoding_key, &self.validation)
                    .map(drop)
                    .map_err(|_| TokenRejected)
            }
        }
    }

    // ── Unit tests ────────────────────────────────────────────────────────────────

    #[cfg(test)]
    mod tests {
        use super::*;
        use axum::{
            body::Body,
            http::{Method, Request, StatusCode},
        };
        use core::assert_matches;
        use tower::{Service, ServiceExt};

        // ── ApiKeyConfig construction ────────────────────────────────────────────

        #[test]
        fn api_key_config_debug_redacts_key_material() {
            let config = ApiKeyConfig::new(&["test-key-one"]).unwrap();
            let debug = format!("{config:?}");
            assert!(
                debug.contains("redacted"),
                "debug output must redact keys: {debug}"
            );
            assert!(
                !debug.contains("hmac_key: ["),
                "hmac_key must not appear as raw bytes: {debug}"
            );
        }

        #[test]
        fn empty_key_list_is_rejected() {
            let err = ApiKeyConfig::new(&[]).unwrap_err();
            assert_matches!(err, AuthConfigError::EmptyKeyList);
        }

        #[test]
        fn key_with_whitespace_is_rejected() {
            let err = ApiKeyConfig::new(&["valid-key", "bad key"]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn key_with_leading_whitespace_is_rejected() {
            let err = ApiKeyConfig::new(&[" leading"]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn key_with_trailing_whitespace_is_rejected() {
            let err = ApiKeyConfig::new(&["trailing "]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn valid_single_key_is_accepted() {
            assert!(ApiKeyConfig::new(&["valid-key"]).is_ok());
        }

        #[test]
        fn valid_multiple_keys_are_accepted() {
            assert!(ApiKeyConfig::new(&["key-one", "key-two", "key-three"]).is_ok());
        }

        // ── Token verifier layer ─────────────────────────────────────────────────

        struct ExactToken(&'static str);

        impl TokenVerifier for ExactToken {
            fn verify(&self, token: &str) -> Result<(), TokenRejected> {
                if token == self.0 {
                    Ok(())
                } else {
                    Err(TokenRejected)
                }
            }
        }

        fn ok_service() -> tower::util::ServiceFn<OkFn> {
            tower::service_fn(|_req: Request<Body>| {
                std::future::ready(Ok::<_, std::convert::Infallible>(
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::empty())
                        .unwrap(),
                ))
            })
        }

        async fn status_with<V: TokenVerifier>(
            verifier: V,
            method: Method,
            authorization: Option<&str>,
        ) -> StatusCode {
            let mut svc = JwtAuthLayer::new(verifier).layer(ok_service());
            let mut builder = Request::builder().method(method);
            if let Some(value) = authorization {
                builder = builder.header("Authorization", value);
            }
            let req = builder.body(Body::empty()).unwrap();
            svc.ready().await.unwrap().call(req).await.unwrap().status()
        }

        #[tokio::test]
        async fn custom_verifier_accepts_valid_token() {
            let status = status_with(ExactToken("good"), Method::GET, Some("Bearer good")).await;
            assert_eq!(status, StatusCode::OK);
        }

        #[tokio::test]
        async fn custom_verifier_rejects_invalid_token() {
            let status = status_with(ExactToken("good"), Method::GET, Some("Bearer bad")).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }

        #[tokio::test]
        async fn verifier_missing_or_non_bearer_header_returns_401() {
            let missing = status_with(ExactToken("good"), Method::GET, None).await;
            let basic = status_with(ExactToken("good"), Method::GET, Some("Basic good")).await;
            assert_eq!(missing, StatusCode::UNAUTHORIZED);
            assert_eq!(basic, StatusCode::UNAUTHORIZED);
        }

        #[tokio::test]
        async fn verifier_not_called_for_options() {
            struct Panics;
            impl TokenVerifier for Panics {
                fn verify(&self, _token: &str) -> Result<(), TokenRejected> {
                    panic!("verifier must not run for OPTIONS");
                }
            }
            let status = status_with(Panics, Method::OPTIONS, None).await;
            assert_eq!(status, StatusCode::OK);
        }

        #[tokio::test]
        async fn non_utf8_token_returns_401() {
            let mut svc = JwtAuthLayer::new(ExactToken("good")).layer(ok_service());
            let req = Request::builder()
                .header(
                    "Authorization",
                    axum::http::HeaderValue::from_bytes(b"Bearer \xff\xfe").unwrap(),
                )
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }

        // The `NoCryptoProvider` path needs both `jsonwebtoken` backends enabled (or none),
        // which this workspace's manifest cannot express, so only the success path is tested.
        #[cfg(feature = "http-auth-jwt")]
        mod hs256 {
            use super::*;
            use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
            use serde::{Deserialize, Serialize};

            const SECRET: &[u8] = b"test-secret-of-at-least-32-bytes";
            const FAR_FUTURE: u64 = 4_102_444_800;

            #[derive(Serialize, Deserialize)]
            struct Claims {
                exp: u64,
            }

            fn verifier(secret: &[u8]) -> JsonWebTokenVerifier<Claims> {
                JsonWebTokenVerifier::new(
                    DecodingKey::from_secret(secret).unwrap(),
                    Validation::new(Algorithm::HS256),
                )
                .unwrap()
            }

            fn token(secret: &[u8], exp: u64) -> String {
                jsonwebtoken::encode(
                    &Header::new(Algorithm::HS256),
                    &Claims { exp },
                    &EncodingKey::from_secret(secret).unwrap(),
                )
                .unwrap()
            }

            #[test]
            fn hmac_floor_is_measured_on_the_decoded_base64_secret() {
                // 30 'k' bytes encode to ten "a2tr" groups; the tail adds the 31st or 32nd.
                let new = |tail: &str| {
                    let secret = format!("{}{tail}", "a2tr".repeat(10));
                    JsonWebTokenVerifier::<Claims>::new(
                        DecodingKey::from_base64_secret(&secret).unwrap(),
                        Validation::new(Algorithm::HS256),
                    )
                };

                assert!(new("a2s=").is_ok());
                assert_eq!(
                    new("aw==").err(),
                    Some(JsonWebTokenVerifierError::HmacSecretTooShort {
                        required_bytes: 32,
                        actual_bytes: 31,
                    })
                );
            }

            #[test]
            fn hmac_key_with_only_asymmetric_algorithms_uses_the_32_byte_floor() {
                let new = |len: usize| {
                    JsonWebTokenVerifier::<Claims>::new(
                        DecodingKey::from_secret(&vec![b'k'; len]).unwrap(),
                        Validation::new(Algorithm::RS256),
                    )
                };

                assert!(new(32).is_ok());
                assert!(new(31).is_err());
            }

            #[test]
            fn new_succeeds_with_single_backend_feature() {
                let result = JsonWebTokenVerifier::<Claims>::new(
                    DecodingKey::from_secret(SECRET).unwrap(),
                    Validation::new(Algorithm::HS256),
                );
                assert!(result.is_ok());
            }

            #[tokio::test]
            async fn valid_hs256_token_returns_200() {
                let bearer = format!("Bearer {}", token(SECRET, FAR_FUTURE));
                let status = status_with(verifier(SECRET), Method::GET, Some(&bearer)).await;
                assert_eq!(status, StatusCode::OK);
            }

            #[tokio::test]
            async fn wrong_secret_returns_401() {
                let bearer = format!(
                    "Bearer {}",
                    token(b"another-secret-of-32-bytes!!!!!", FAR_FUTURE)
                );
                let status = status_with(verifier(SECRET), Method::GET, Some(&bearer)).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED);
            }

            #[tokio::test]
            async fn expired_token_returns_401() {
                let bearer = format!("Bearer {}", token(SECRET, 1));
                let status = status_with(verifier(SECRET), Method::GET, Some(&bearer)).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED);
            }

            #[tokio::test]
            async fn garbage_token_returns_401() {
                let status =
                    status_with(verifier(SECRET), Method::GET, Some("Bearer not.a.jwt")).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED);
            }
        }

        // ── Helper to build a test service ───────────────────────────────────────

        type OkFn = fn(
            Request<Body>,
        )
            -> std::future::Ready<Result<Response<Body>, std::convert::Infallible>>;
        type TestSvc = ApiKeyAuthService<tower::util::ServiceFn<OkFn>>;

        fn make_service(key: &str) -> TestSvc {
            let config = ApiKeyConfig::new(&[key]).expect("valid key");
            let layer = ApiKeyAuthLayer::new(config);
            layer.layer(tower::service_fn(|_req: Request<Body>| {
                std::future::ready(Ok::<_, std::convert::Infallible>(
                    Response::builder()
                        .status(StatusCode::OK)
                        .body(Body::empty())
                        .unwrap(),
                ))
            }))
        }

        // ── Authentication behaviour ─────────────────────────────────────────────

        #[tokio::test]
        async fn valid_bearer_token_returns_200() {
            let mut svc = make_service("my-secret-key");
            let req = Request::builder()
                .method(Method::GET)
                .header("Authorization", "Bearer my-secret-key")
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }

        #[tokio::test]
        async fn valid_x_pjs_api_key_returns_200() {
            let mut svc = make_service("my-secret-key");
            let req = Request::builder()
                .method(Method::GET)
                .header("X-PJS-API-Key", "my-secret-key")
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }

        #[tokio::test]
        async fn wrong_token_returns_401() {
            let mut svc = make_service("my-secret-key");
            let req = Request::builder()
                .method(Method::GET)
                .header("Authorization", "Bearer wrong-key")
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }

        #[tokio::test]
        async fn missing_header_returns_401() {
            let mut svc = make_service("my-secret-key");
            let req = Request::builder()
                .method(Method::GET)
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        }

        #[tokio::test]
        async fn options_bypasses_auth() {
            // OPTIONS must pass through even with no auth header.
            let mut svc = make_service("my-secret-key");
            let req = Request::builder()
                .method(Method::OPTIONS)
                .body(Body::empty())
                .unwrap();
            let resp = svc.ready().await.unwrap().call(req).await.unwrap();
            // The inner handler returns 200; auth must not block OPTIONS.
            assert_eq!(resp.status(), StatusCode::OK);
        }

        // ── matches_any timing correctness (structural, not wall-clock) ──────────

        #[test]
        fn matches_any_correct_single_key() {
            let config = ApiKeyConfig::new(&["secret"]).unwrap();
            let state = ApiKeyState {
                hmac_key: config.hmac_key,
                tags: config.keys,
            };
            assert!(matches_any(&state, b"secret"));
            assert!(!matches_any(&state, b"wrong"));
        }

        #[test]
        fn matches_any_correct_multiple_keys() {
            let config = ApiKeyConfig::new(&["key-a", "key-b", "key-c"]).unwrap();
            let state = ApiKeyState {
                hmac_key: config.hmac_key,
                tags: config.keys,
            };
            assert!(matches_any(&state, b"key-a"));
            assert!(matches_any(&state, b"key-b"));
            assert!(matches_any(&state, b"key-c"));
            assert!(!matches_any(&state, b"key-d"));
        }

        // ── extract_token ────────────────────────────────────────────────────────

        #[test]
        fn extract_token_bearer() {
            let req = Request::builder()
                .header("Authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap();
            assert_eq!(extract_token(&req), Some(b"test-token".as_slice()));
        }

        #[test]
        fn extract_token_x_pjs_api_key() {
            let req = Request::builder()
                .header("X-PJS-API-Key", "test-token")
                .body(Body::empty())
                .unwrap();
            assert_eq!(extract_token(&req), Some(b"test-token".as_slice()));
        }

        #[test]
        fn extract_token_none_when_absent() {
            let req = Request::builder().body(Body::empty()).unwrap();
            assert_eq!(extract_token(&req), None);
        }

        #[test]
        fn extract_token_bearer_preferred_over_x_pjs() {
            let req = Request::builder()
                .header("Authorization", "Bearer bearer-val")
                .header("X-PJS-API-Key", "api-key-val")
                .body(Body::empty())
                .unwrap();
            assert_eq!(extract_token(&req), Some(b"bearer-val".as_slice()));
        }
    }
}

// Re-export everything from the inner module under the feature gate.
#[cfg(feature = "http-server")]
pub use inner::{
    ApiKeyAuthLayer, ApiKeyAuthService, ApiKeyConfig, AuthConfigError, JwtAuthLayer,
    JwtAuthService, TokenRejected, TokenVerifier,
};

#[cfg(all(feature = "http-server", feature = "http-auth-jwt"))]
pub use inner::{JsonWebTokenVerifier, JsonWebTokenVerifierError};

#[cfg(all(feature = "http-server", feature = "http-auth-ml-dsa"))]
mod ml_dsa;

#[cfg(all(feature = "http-server", feature = "http-auth-ml-dsa"))]
pub use ml_dsa::{
    JwkProblem, MlDsaAlgorithm, MlDsaKeyError, MlDsaPublicKey, MlDsaSignError, MlDsaSigningKey,
    MlDsaVerifier,
};
