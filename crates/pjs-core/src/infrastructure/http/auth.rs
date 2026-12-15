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
//!   computer could recover the issuer key and forge tokens. Always refused at
//!   construction; use `MlDsaVerifier` or a custom [`TokenVerifier`].
//!
//! With feature `http-auth-ml-dsa`, `MlDsaVerifier` verifies ML-DSA (FIPS 204, RFC 9964)
//! tokens and `MlDsaSigningKey` issues them. This is the post-quantum choice when
//! asymmetric key distribution is required.
//!
//! ## Identity and ownership
//!
//! Both layers insert the caller's [`Principal`](crate::domain::principal::Principal)
//! into the request extensions, and the REST adapter grants access to a session only
//! to the principal that created it. Without a PJS auth layer every caller is
//! `Anonymous` and shares one trust domain.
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
        http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode, header},
    };
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Sha256;
    use std::{
        collections::HashSet,
        fmt,
        future::Future,
        pin::Pin,
        sync::Arc,
        task::{Context, Poll},
    };
    use subtle::{Choice, ConditionallySelectable, ConstantTimeEq};
    use tower::{Layer, Service};
    use zeroize::Zeroizing;

    use crate::domain::principal::{
        AuthenticatedPrincipal, Principal, PrincipalName, TokenSubject,
    };
    use crate::infrastructure::http::headers;

    type HmacSha256 = Hmac<Sha256>;

    // ── Error type ──────────────────────────────────────────────────────────────

    /// Errors that can occur when constructing an auth layer from a key list.
    #[derive(Debug, thiserror::Error)]
    pub enum AuthConfigError {
        /// Returned when the key list passed to the constructor is empty.
        #[error("API key list must not be empty")]
        EmptyKeyList,
        /// Returned when a key is an empty string.
        #[error("API key must not be empty")]
        EmptyKey,
        /// Returned when any key contains ASCII whitespace characters.
        ///
        /// Keys with leading or trailing whitespace are almost always a configuration
        /// error (copy-paste of a quoted value, trailing newline, etc.). Rejecting them
        /// at construction time prevents silent authentication failures later.
        #[error("API key must not contain whitespace")]
        WhitespaceInKey,
        /// Returned when the same secret is configured twice, which would make the
        /// caller's identity ambiguous.
        #[error("API key is configured more than once")]
        DuplicateKey,
        /// Returned when the system RNG fails to seed the per-process HMAC key.
        #[error("failed to seed HMAC key from system RNG: {0}")]
        RngFailure(getrandom::Error),
    }

    // ── Internal state ───────────────────────────────────────────────────────────

    /// Shared, reference-counted state stored inside each cloned layer/service.
    pub struct ApiKeyState {
        /// Per-process random seed. Used only for tag derivation — never exported or logged.
        hmac_key: Zeroizing<[u8; 32]>,
        /// Pre-computed 32-byte HMAC-SHA256 tags of every configured API key.
        ///
        /// Fixed width regardless of original key length, so comparison cannot leak
        /// length classes.
        tags: Vec<[u8; 32]>,
        /// Owner of the key at the same index of `tags`.
        names: Vec<PrincipalName>,
    }

    // ── ApiKeyConfig (held by callers, consumed by ApiKeyAuthLayer::new) ────────

    /// Configuration for [`ApiKeyAuthLayer`].
    ///
    /// Contains the pre-processed HMAC tags of all accepted API keys plus the
    /// per-process random seed used to derive those tags.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::principal::PrincipalName;
    /// use pjson_rs::infrastructure::http::auth::{ApiKeyAuthLayer, ApiKeyConfig};
    ///
    /// let alice = PrincipalName::new("alice")?;
    /// // Two keys of one principal allow rotation without losing its sessions.
    /// let config = ApiKeyConfig::new([(alice.clone(), "key-old"), (alice, "key-new")])?;
    /// let _layer = ApiKeyAuthLayer::new(config);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub struct ApiKeyConfig {
        /// HMAC-SHA256 tags of all configured API keys.
        pub(crate) keys: Vec<[u8; 32]>,
        /// Per-process seed used to derive tags. Never exported.
        pub(crate) hmac_key: Zeroizing<[u8; 32]>,
        names: Vec<PrincipalName>,
    }

    impl ApiKeyConfig {
        /// Construct from `(owner, key)` pairs. One owner may hold several keys.
        ///
        /// # Errors
        ///
        /// - [`AuthConfigError::EmptyKeyList`] — no pair was supplied.
        /// - [`AuthConfigError::EmptyKey`] — any key is empty.
        /// - [`AuthConfigError::WhitespaceInKey`] — any key contains ASCII whitespace.
        /// - [`AuthConfigError::DuplicateKey`] — two pairs share one key.
        /// - [`AuthConfigError::RngFailure`] — the system RNG could not generate the HMAC seed.
        pub fn new<'a>(
            entries: impl IntoIterator<Item = (PrincipalName, &'a str)>,
        ) -> Result<Self, AuthConfigError> {
            let mut hmac_key = Zeroizing::new([0u8; 32]);
            getrandom::fill(hmac_key.as_mut_slice()).map_err(AuthConfigError::RngFailure)?;

            let mut keys = Vec::new();
            let mut names = Vec::new();
            let mut seen = HashSet::new();
            for (name, key) in entries {
                if key.is_empty() {
                    return Err(AuthConfigError::EmptyKey);
                }
                if key.bytes().any(|b| b.is_ascii_whitespace()) {
                    return Err(AuthConfigError::WhitespaceInKey);
                }
                let tag = hmac_tag(&hmac_key, key.as_bytes());
                if !seen.insert(tag) {
                    return Err(AuthConfigError::DuplicateKey);
                }
                keys.push(tag);
                names.push(name);
            }
            if keys.is_empty() {
                return Err(AuthConfigError::EmptyKeyList);
            }
            Ok(Self {
                keys,
                hmac_key,
                names,
            })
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
                    names: config.names,
                }),
            }
        }
    }

    impl<S> Layer<S> for ApiKeyAuthLayer {
        type Service = ApiKeyAuthService<S>;

        fn layer(&self, inner: S) -> Self::Service {
            AuthService {
                inner,
                auth: self.inner.clone(),
            }
        }
    }

    // ── Service ───────────────────────────────────────────────────────────────────

    /// The credential check of one auth layer; sealed because this module is private.
    pub trait Authenticate: Send + Sync + 'static {
        /// The caller identified by an acceptable credential in the request headers.
        fn authenticate(&self, headers: &HeaderMap) -> Option<Principal>;
    }

    impl Authenticate for ApiKeyState {
        fn authenticate(&self, headers: &HeaderMap) -> Option<Principal> {
            let name = matching_owner(self, api_key_token(headers)?)?;
            Some(Principal::Authenticated(AuthenticatedPrincipal::api_key(
                name.clone(),
            )))
        }
    }

    /// Request flow shared by both layers: `OPTIONS` bypass, credential check, `401`.
    pub struct AuthService<S, A> {
        inner: S,
        auth: Arc<A>,
    }

    impl<S: Clone, A> Clone for AuthService<S, A> {
        fn clone(&self) -> Self {
            Self {
                inner: self.inner.clone(),
                auth: self.auth.clone(),
            }
        }
    }

    /// The [`Service`] produced by [`ApiKeyAuthLayer`].
    pub type ApiKeyAuthService<S> = AuthService<S, ApiKeyState>;

    impl<S, A> Service<Request<Body>> for AuthService<S, A>
    where
        S: Service<Request<Body>, Response = Response<Body>> + Clone + Send + 'static,
        S::Future: Send + 'static,
        A: Authenticate,
    {
        type Response = Response<Body>;
        type Error = S::Error;
        type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

        fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            self.inner.poll_ready(cx)
        }

        fn call(&mut self, mut req: Request<Body>) -> Self::Future {
            // CORS preflight bypass: browsers do not send Authorization on OPTIONS
            // (Fetch spec §3.7). Even with CORS layered outside auth, this is a
            // defensive bypass for direct OPTIONS hits and non-browser preflight.
            if req.method() == Method::OPTIONS {
                return Box::pin(self.inner.call(req));
            }

            let auth = self.auth.clone();
            let mut inner = self.inner.clone();

            Box::pin(async move {
                match auth.authenticate(req.headers()) {
                    Some(principal) => {
                        req.extensions_mut().insert(principal);
                        inner.call(req).await
                    }
                    None => Ok(unauthorized_response()),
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

    /// Constant-time key lookup.
    ///
    /// Tags the candidate with the stored HMAC key and compares against every stored tag
    /// using `ConstantTimeEq`. The full list is always iterated — no early return —
    /// and the matching index is selected without branching, to prevent timing-based
    /// key-index discovery.
    fn matching_owner<'a>(state: &'a ApiKeyState, candidate: &[u8]) -> Option<&'a PrincipalName> {
        let candidate_tag = hmac_tag(&state.hmac_key, candidate);
        let mut found = Choice::from(0);
        let mut index = 0u32;
        for (position, tag) in (0u32..).zip(&state.tags) {
            let hit = tag.ct_eq(&candidate_tag);
            index.conditional_assign(&position, hit);
            found |= hit;
        }
        // Single branch on the aggregate result — leaks only the unavoidable
        // "any match vs. no match" bit, which is inherent to the 200/401 response split.
        if !bool::from(found) {
            return None;
        }
        state.names.get(usize::try_from(index).ok()?)
    }

    /// Extract the token of an `Authorization: Bearer <token>` header.
    ///
    /// The scheme is matched case-insensitively (RFC 9110 section 11.1) and ASCII
    /// whitespace around the token is ignored. Borrows from the header value.
    fn bearer_token(headers: &HeaderMap) -> Option<&[u8]> {
        let value = headers.get(header::AUTHORIZATION)?.as_bytes();
        let (scheme, token) = value.split_at_checked(b"Bearer ".len())?;
        scheme
            .eq_ignore_ascii_case(b"Bearer ")
            .then(|| token.trim_ascii())
    }

    /// The API key candidate: a Bearer token, else `X-PJS-API-Key`.
    fn api_key_token(request_headers: &HeaderMap) -> Option<&[u8]> {
        bearer_token(request_headers).or_else(|| {
            request_headers
                .get(headers::API_KEY)
                .map(|value| value.as_bytes().trim_ascii())
        })
    }

    /// Build a `401 Unauthorized` response with a JSON body.
    pub(crate) fn unauthorized_response() -> Response<Body> {
        let body = serde_json::json!({ "error": "Unauthorized" }).to_string();
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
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
    /// - `token` is the whitespace-trimmed value after the `Bearer` scheme, validated
    ///   as UTF-8 by the caller.
    /// - Return `Ok(subject)` only for a token that is authentic and currently valid,
    ///   naming the caller; sessions are owned by that [`TokenSubject`].
    /// - The returned subject must be unique per issuer. A deployment that accepts
    ///   tokens of several issuers must require `iss`. Every key of a
    ///   [`KeySet`](super::KeySet) is trusted to assert any issuer, so issuers that
    ///   distrust each other need separate verifiers.
    /// - Verification runs on the request path: it must be synchronous, bounded in
    ///   time, and must not panic on attacker-controlled input.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::principal::{PrincipalName, TokenSubject};
    /// use pjson_rs::infrastructure::http::auth::{TokenRejected, TokenVerifier};
    ///
    /// struct StaticToken(&'static str);
    ///
    /// impl TokenVerifier for StaticToken {
    ///     fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected> {
    ///         if token != self.0 {
    ///             return Err(TokenRejected);
    ///         }
    ///         PrincipalName::new("service")
    ///             .map(Into::into)
    ///             .map_err(|_| TokenRejected)
    ///     }
    /// }
    ///
    /// let verifier = StaticToken("opaque-token");
    /// assert!(verifier.verify("opaque-token").is_ok());
    /// assert!(verifier.verify("other").is_err());
    /// ```
    pub trait TokenVerifier: Send + Sync + 'static {
        /// Verify `token`, returning [`TokenRejected`] when it must not be accepted.
        fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected>;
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
    /// use pjson_rs::domain::principal::{PrincipalName, TokenSubject};
    /// use pjson_rs::infrastructure::http::auth::{JwtAuthLayer, TokenRejected, TokenVerifier};
    ///
    /// struct AllowAll;
    ///
    /// impl TokenVerifier for AllowAll {
    ///     fn verify(&self, _token: &str) -> Result<TokenSubject, TokenRejected> {
    ///         PrincipalName::new("anyone")
    ///             .map(Into::into)
    ///             .map_err(|_| TokenRejected)
    ///     }
    /// }
    ///
    /// let _layer = JwtAuthLayer::new(AllowAll);
    /// ```
    pub struct JwtAuthLayer<V> {
        verifier: Arc<BearerVerifier<V>>,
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
                verifier: Arc::new(BearerVerifier(verifier)),
            }
        }
    }

    impl<S, V: TokenVerifier> Layer<S> for JwtAuthLayer<V> {
        type Service = JwtAuthService<S, V>;

        fn layer(&self, inner: S) -> Self::Service {
            AuthService {
                inner,
                auth: self.verifier.clone(),
            }
        }
    }

    /// A [`TokenVerifier`] as the credential check of [`AuthService`].
    pub struct BearerVerifier<V>(V);

    impl<V: TokenVerifier> Authenticate for BearerVerifier<V> {
        fn authenticate(&self, headers: &HeaderMap) -> Option<Principal> {
            let token = std::str::from_utf8(bearer_token(headers)?).ok()?;
            let subject = self.0.verify(token).ok()?;
            Some(Principal::Authenticated(AuthenticatedPrincipal::bearer(
                subject,
            )))
        }
    }

    /// The [`Service`] produced by [`JwtAuthLayer`].
    pub type JwtAuthService<S, V> = AuthService<S, BearerVerifier<V>>;

    // ── jsonwebtoken adapter (feature-gated) ──────────────────────────────────────

    #[cfg(feature = "http-auth-jwt")]
    pub use jsonwebtoken_adapter::{JsonWebTokenVerifier, JsonWebTokenVerifierError};

    #[cfg(feature = "http-auth-jwt")]
    mod jsonwebtoken_adapter {
        use super::{PrincipalName, TokenRejected, TokenSubject, TokenVerifier};
        use crate::infrastructure::http::auth::{KeyRotation, KeySet};
        use jsonwebtoken::{
            Algorithm, AlgorithmFamily, DecodingKey, Validation, crypto::CryptoProvider,
        };
        use serde::{Deserialize, Deserializer, de, de::DeserializeOwned};
        use serde_json::{Map, Value};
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
            /// `validation.algorithms` lists a quantum-vulnerable signature scheme.
            #[error("{0:?} is a classical algorithm; use MlDsaVerifier or a custom TokenVerifier")]
            ClassicalAlgorithm(Algorithm),
            /// The key set serves another algorithm family than `validation.algorithms`.
            #[error("key set does not match the family of the allowed algorithms")]
            KeyFamilyMismatch,
        }

        /// The caller's `sub` decoded next to the caller-defined claims.
        struct SubjectAndClaims<C> {
            subject: TokenSubject,
            _claims: C,
        }

        impl<'de, C: DeserializeOwned> Deserialize<'de> for SubjectAndClaims<C> {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let claims = Map::<String, Value>::deserialize(deserializer)?;
                let subject = claims
                    .get("sub")
                    .and_then(Value::as_str)
                    .ok_or_else(|| de::Error::missing_field("sub"))?;
                let subject = PrincipalName::new(subject).map_err(de::Error::custom)?;
                let issuer = claims
                    .get("iss")
                    .map(|issuer| {
                        issuer
                            .as_str()
                            .ok_or_else(|| de::Error::custom("iss is not a string"))
                            .and_then(|issuer| {
                                PrincipalName::new(issuer).map_err(de::Error::custom)
                            })
                    })
                    .transpose()?;
                let subject = TokenSubject::new(issuer, subject);
                let claims = C::deserialize(Value::Object(claims)).map_err(de::Error::custom)?;
                Ok(Self {
                    subject,
                    _claims: claims,
                })
            }
        }

        /// [`TokenVerifier`] adapter over the `jsonwebtoken` crate.
        ///
        /// The token subject (`sub`, required) and issuer (`iss`, optional) become
        /// the caller's principal; see the [`TokenVerifier`] contract, and require
        /// the issuer with [`Validation::set_issuer`] when several are accepted.
        /// Claims
        /// type `C` must be [`DeserializeOwned`] and decode from the same claims; its
        /// value is discarded. Callers configure the [`Validation`] (algorithm, issuer,
        /// audience, expiry) before passing it in.
        ///
        /// # Algorithm choice and post-quantum status
        ///
        /// - `HS256`/`HS384`/`HS512` with a secret of at least 256 bits is symmetric and
        ///   post-quantum safe. It is the recommended choice, and about 100x cheaper to
        ///   verify than RS256 — at 1 000 req/s or more RS256 saturates a CPU core.
        /// - `RS*`, `PS*`, `ES*` and `EdDSA` are classical-only: a cryptographically
        ///   relevant quantum computer can recover the issuer key from its public key
        ///   and forge tokens. They are always refused at construction. When asymmetric
        ///   key distribution is a hard requirement, use the post-quantum `MlDsaVerifier`
        ///   (feature `http-auth-ml-dsa`, RFC 9964) or implement [`TokenVerifier`].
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
            keys: KeyRotation<DecodingKey>,
            validation: Validation,
            _claims: PhantomData<fn() -> C>,
        }

        impl<C> JsonWebTokenVerifier<C> {
            /// Construct from a decoding key and validation parameters, refusing
            /// classical signature algorithms.
            ///
            /// # Errors
            ///
            /// [`JsonWebTokenVerifierError::ClassicalAlgorithm`] when
            /// `validation.algorithms` lists RS\*, PS\*, ES\* or EdDSA.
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
            /// entry (empty) uses the HS256 floor of 32
            /// bytes; `jsonwebtoken` itself does not reject that pairing at construction,
            /// it only fails every token at verification. The length is that of the
            /// decoded secret, so a key from `DecodingKey::from_base64_secret` is
            /// measured after decoding.
            pub fn new(
                decoding_key: DecodingKey,
                validation: Validation,
            ) -> Result<Self, JsonWebTokenVerifierError> {
                let keys = KeyRotation::new(KeySet::single(decoding_key));
                Self::checked(keys, validation)
            }

            /// Verify against a key set selected by the token header `kid` and
            /// replaceable at runtime, refusing classical algorithms.
            ///
            /// # Errors
            ///
            /// As [`new`](Self::new), plus
            /// [`JsonWebTokenVerifierError::KeyFamilyMismatch`] when the keys do not
            /// serve every algorithm of `validation`. A key swapped in later that is
            /// too short for HMAC rejects its tokens.
            ///
            /// # Examples
            ///
            /// ```
            /// use jsonwebtoken::{Algorithm, DecodingKey, Validation};
            /// use pjson_rs::infrastructure::http::auth::{
            ///     JsonWebTokenVerifier, KeyId, KeyRotation, KeySet,
            /// };
            ///
            /// let old = DecodingKey::from_secret(&[1; 32])?;
            /// let new = DecodingKey::from_secret(&[2; 32])?;
            /// let rotation = KeyRotation::new(KeySet::with_ids([(KeyId::new("old")?, old)])?);
            /// let _verifier = JsonWebTokenVerifier::<serde_json::Value>::with_rotating_keys(
            ///     rotation.clone(),
            ///     Validation::new(Algorithm::HS256),
            /// )?;
            /// rotation.replace(KeySet::with_ids([(KeyId::new("new")?, new)])?)?;
            /// # Ok::<(), Box<dyn std::error::Error>>(())
            /// ```
            pub fn with_rotating_keys(
                keys: KeyRotation<DecodingKey>,
                validation: Validation,
            ) -> Result<Self, JsonWebTokenVerifierError> {
                let family = keys.current().family();
                if validation
                    .algorithms
                    .iter()
                    .any(|algorithm| algorithm.family() != family)
                {
                    return Err(JsonWebTokenVerifierError::KeyFamilyMismatch);
                }
                Self::checked(keys, validation)
            }

            fn checked(
                keys: KeyRotation<DecodingKey>,
                validation: Validation,
            ) -> Result<Self, JsonWebTokenVerifierError> {
                if CryptoProvider::try_get_default().is_none() {
                    return Err(JsonWebTokenVerifierError::NoCryptoProvider);
                }
                let classical = validation.algorithms.iter().copied().find(|algorithm| {
                    !matches!(
                        algorithm,
                        Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512
                    )
                });
                if let Some(algorithm) = classical {
                    return Err(JsonWebTokenVerifierError::ClassicalAlgorithm(algorithm));
                }
                for key in keys.current().keys() {
                    check_hmac_floor(key, &validation)?;
                }
                Ok(Self {
                    keys,
                    validation,
                    _claims: PhantomData,
                })
            }
        }

        fn check_hmac_floor(
            key: &DecodingKey,
            validation: &Validation,
        ) -> Result<(), JsonWebTokenVerifierError> {
            if key.family() == AlgorithmFamily::Hmac
                && let Ok(secret) = key.try_get_as_bytes()
            {
                let required_bytes = hmac_minimum_bytes(&validation.algorithms);
                if secret.len() < required_bytes {
                    return Err(JsonWebTokenVerifierError::HmacSecretTooShort {
                        required_bytes,
                        actual_bytes: secret.len(),
                    });
                }
            }
            Ok(())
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
                    .field("keys", &self.keys)
                    .finish_non_exhaustive()
            }
        }

        impl<C: DeserializeOwned + 'static> TokenVerifier for JsonWebTokenVerifier<C> {
            fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected> {
                let keys = self.keys.current();
                let header = keys
                    .is_named()
                    .then(|| jsonwebtoken::decode_header(token))
                    .transpose()
                    .map_err(|_| TokenRejected)?;
                let key = keys
                    .select(|| header.as_ref()?.kid.as_deref())
                    .ok_or(TokenRejected)?;
                check_hmac_floor(key, &self.validation).map_err(|_| TokenRejected)?;
                jsonwebtoken::decode::<SubjectAndClaims<C>>(token, key, &self.validation)
                    .map(|data| data.claims.subject)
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

        fn name(text: &str) -> PrincipalName {
            PrincipalName::new(text).unwrap()
        }

        fn config(keys: &[&str]) -> Result<ApiKeyConfig, AuthConfigError> {
            ApiKeyConfig::new(
                keys.iter()
                    .enumerate()
                    .map(|(i, key)| (name(&format!("owner-{i}")), *key)),
            )
        }

        // ── ApiKeyConfig construction ────────────────────────────────────────────

        #[test]
        fn api_key_config_rejects_an_empty_key() {
            let name = PrincipalName::new("alice").expect("name");
            let result = ApiKeyConfig::new([(name, "")]);
            std::assert_matches!(result, Err(AuthConfigError::EmptyKey));
        }

        #[test]
        fn duplicate_secret_is_rejected() {
            assert_matches!(
                config(&["same", "same"]).unwrap_err(),
                AuthConfigError::DuplicateKey
            );
        }

        #[test]
        fn api_key_config_debug_redacts_key_material() {
            let config = config(&["test-key-one"]).unwrap();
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
            let err = config(&[]).unwrap_err();
            assert_matches!(err, AuthConfigError::EmptyKeyList);
        }

        #[test]
        fn key_with_whitespace_is_rejected() {
            let err = config(&["valid-key", "bad key"]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn key_with_leading_whitespace_is_rejected() {
            let err = config(&[" leading"]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn key_with_trailing_whitespace_is_rejected() {
            let err = config(&["trailing "]).unwrap_err();
            assert_matches!(err, AuthConfigError::WhitespaceInKey);
        }

        #[test]
        fn valid_single_key_is_accepted() {
            assert!(config(&["valid-key"]).is_ok());
        }

        #[test]
        fn valid_multiple_keys_are_accepted() {
            assert!(config(&["key-one", "key-two", "key-three"]).is_ok());
        }

        // ── Token verifier layer ─────────────────────────────────────────────────

        struct ExactToken(&'static str);

        impl TokenVerifier for ExactToken {
            fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected> {
                if token == self.0 {
                    Ok(name("exact").into())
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
                fn verify(&self, _token: &str) -> Result<TokenSubject, TokenRejected> {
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
            use crate::infrastructure::http::auth::{KeyRotation, KeySet};
            use jsonwebtoken::{
                Algorithm, AlgorithmFamily, DecodingKey, EncodingKey, Header, Validation,
            };
            use serde::{Deserialize, Serialize};

            const SECRET: &[u8] = b"test-secret-of-at-least-32-bytes";
            const FAR_FUTURE: u64 = 4_102_444_800;
            const CLASSICAL: [Algorithm; 9] = [
                Algorithm::RS256,
                Algorithm::RS384,
                Algorithm::RS512,
                Algorithm::PS256,
                Algorithm::PS384,
                Algorithm::PS512,
                Algorithm::ES256,
                Algorithm::ES384,
                Algorithm::EdDSA,
            ];

            #[derive(Serialize, Deserialize)]
            struct Claims {
                exp: u64,
                #[serde(default)]
                sub: String,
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
                    &Claims {
                        exp,
                        sub: "alice".to_owned(),
                    },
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
            fn hmac_key_with_no_algorithms_uses_the_32_byte_floor() {
                let new = |len: usize| {
                    let mut validation = Validation::new(Algorithm::HS256);
                    validation.algorithms.clear();
                    JsonWebTokenVerifier::<Claims>::new(
                        DecodingKey::from_secret(&vec![b'k'; len]).unwrap(),
                        validation,
                    )
                };

                assert!(new(32).is_ok());
                assert!(new(31).is_err());
            }

            #[test]
            fn every_classical_algorithm_is_refused_by_new_alone_or_mixed() {
                for algorithm in CLASSICAL {
                    for algorithms in [vec![algorithm], vec![Algorithm::HS256, algorithm]] {
                        let mut validation = Validation::new(Algorithm::HS256);
                        validation.algorithms = algorithms;
                        let result = JsonWebTokenVerifier::<Claims>::new(
                            DecodingKey::from_secret(SECRET).unwrap(),
                            validation,
                        );
                        assert_eq!(
                            result.err(),
                            Some(JsonWebTokenVerifierError::ClassicalAlgorithm(algorithm))
                        );
                    }
                }
            }

            #[test]
            fn every_classical_algorithm_is_refused_by_with_rotating_keys() {
                for algorithm in CLASSICAL {
                    let key = match algorithm.family() {
                        AlgorithmFamily::Rsa => DecodingKey::from_rsa_raw_components(&[1], &[1]),
                        AlgorithmFamily::Ec => DecodingKey::from_ec_der(&[1]),
                        AlgorithmFamily::Ed => DecodingKey::from_ed_der(&[1]),
                        AlgorithmFamily::Hmac => unreachable!("{algorithm:?} is classical"),
                    };
                    let mut validation = Validation::new(Algorithm::HS256);
                    validation.algorithms = vec![algorithm];
                    let result = JsonWebTokenVerifier::<Claims>::with_rotating_keys(
                        KeyRotation::new(KeySet::single(key)),
                        validation,
                    );
                    assert_eq!(
                        result.err(),
                        Some(JsonWebTokenVerifierError::ClassicalAlgorithm(algorithm))
                    );
                }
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
            let config = config(&[key]).expect("valid key");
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

        // ── matching_owner correctness (structural, not wall-clock) ─────────────

        #[test]
        fn matching_owner_returns_the_owner_of_the_matched_key() {
            let config = config(&["key-a", "key-b", "key-c"]).unwrap();
            let state = ApiKeyState {
                hmac_key: config.hmac_key,
                tags: config.keys,
                names: config.names,
            };
            for (index, key) in ["key-a", "key-b", "key-c"].iter().enumerate() {
                assert_eq!(
                    matching_owner(&state, key.as_bytes()),
                    Some(&name(&format!("owner-{index}")))
                );
            }
            assert_eq!(matching_owner(&state, b"key-d"), None);
        }

        // ── api_key_token ────────────────────────────────────────────────────────

        #[test]
        fn api_key_token_bearer() {
            let req = Request::builder()
                .header("Authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap();
            assert_eq!(api_key_token(req.headers()), Some(b"test-token".as_slice()));
        }

        #[test]
        fn api_key_token_x_pjs_api_key() {
            let req = Request::builder()
                .header("X-PJS-API-Key", "test-token")
                .body(Body::empty())
                .unwrap();
            assert_eq!(api_key_token(req.headers()), Some(b"test-token".as_slice()));
        }

        #[test]
        fn api_key_token_none_when_absent() {
            let req = Request::builder().body(Body::empty()).unwrap();
            assert_eq!(api_key_token(req.headers()), None);
        }

        #[test]
        fn api_key_token_bearer_preferred_over_x_pjs() {
            let req = Request::builder()
                .header("Authorization", "Bearer bearer-val")
                .header("X-PJS-API-Key", "api-key-val")
                .body(Body::empty())
                .unwrap();
            assert_eq!(api_key_token(req.headers()), Some(b"bearer-val".as_slice()));
        }
    }
}

// Re-export everything from the inner module under the feature gate.
#[cfg(feature = "websocket-server")]
pub(crate) use inner::unauthorized_response;
#[cfg(feature = "http-server")]
pub use inner::{
    ApiKeyAuthLayer, ApiKeyAuthService, ApiKeyConfig, AuthConfigError, JwtAuthLayer,
    JwtAuthService, TokenRejected, TokenVerifier,
};

#[cfg(all(feature = "http-server", feature = "http-auth-jwt"))]
pub use inner::{JsonWebTokenVerifier, JsonWebTokenVerifierError};

#[cfg(feature = "http-server")]
mod key_set;

#[cfg(feature = "http-server")]
pub use key_set::{
    InvalidKeyId, KeyFamilyMismatch, KeyId, KeyRotation, KeySet, KeySetError, VerificationKey,
};

#[cfg(all(feature = "http-server", feature = "http-auth-ml-dsa"))]
mod ml_dsa;

#[cfg(all(feature = "http-server", feature = "http-auth-ml-dsa"))]
pub use ml_dsa::{
    JwkProblem, JwksError, MlDsaAlgorithm, MlDsaKeyError, MlDsaPublicKey, MlDsaSignError,
    MlDsaSigningKey, MlDsaVerifier,
};
