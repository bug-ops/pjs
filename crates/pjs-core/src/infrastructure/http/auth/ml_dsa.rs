//! ML-DSA (FIPS 204) JWT verification and signing per RFC 9964.
//!
//! [`MlDsaVerifier`] is a [`TokenVerifier`] for [`JwtAuthLayer`](super::JwtAuthLayer)
//! that accepts compact JWS tokens signed with ML-DSA-44, ML-DSA-65 or ML-DSA-87. It is
//! post-quantum safe, unlike the RS\*, PS\*, ES\* and EdDSA algorithms of the
//! `jsonwebtoken` adapter. [`MlDsaSigningKey`] issues such tokens.
//!
//! The cryptography comes from `aws-lc-rs` (pure ML-DSA, empty context). The
//! feature `http-auth-ml-dsa` is independent of `http-auth-jwt`.
//!
//! # Verification rules
//!
//! - The header `alg` must equal the selected key's algorithm exactly; there is no
//!   negotiation. A named key set selects the key by the header `kid`.
//!   A `crit` header member rejects the token.
//! - Only compact JWS with three unpadded base64url segments is accepted, up to
//!   16 KiB in total.
//! - The signature is checked over the first two segments before the payload is parsed.
//! - `sub` is required and names the caller.
//! - `exp` is required. `nbf`, `iss` and `aud` are checked when present or configured.
//!   The default leeway is 60 seconds.
//!
//! # Examples
//!
//! ```
//! use pjson_rs::infrastructure::http::auth::{
//!     MlDsaAlgorithm, MlDsaSigningKey, MlDsaVerifier, TokenVerifier,
//! };
//! use serde_json::json;
//!
//! let issuer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa65)?;
//! let token = issuer.sign(&json!({ "sub": "alice", "exp": 4_102_444_800_u64 }))?;
//!
//! let verifier = MlDsaVerifier::new(issuer.public_key());
//! assert_eq!(verifier.verify(&token)?.subject().as_str(), "alice");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod jose;

use self::jose::ClaimPolicy;
use super::{
    KeyId, KeyRotation, KeySet, KeySetError, TokenRejected, TokenVerifier, key_set::MAX_KEYS,
};
use crate::domain::ports::{SystemTimeProvider, TimeProvider};
use crate::domain::principal::TokenSubject;
use aws_lc_rs::{
    encoding::AsDer,
    signature::{
        KeyPair, ML_DSA_44, ML_DSA_44_SIGNING, ML_DSA_65, ML_DSA_65_SIGNING, ML_DSA_87,
        ML_DSA_87_SIGNING, ParsedPublicKey, PqdsaKeyPair, PqdsaSigningAlgorithm,
        PqdsaVerificationAlgorithm,
    },
};
use serde::Serialize;
use std::{fmt, sync::Arc, time::Duration};

/// Default clock skew tolerated for `exp` and `nbf`, matching `jsonwebtoken`.
const DEFAULT_LEEWAY: Duration = Duration::from_mins(1);

/// ML-DSA parameter set, named as in RFC 9964.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MlDsaAlgorithm {
    /// ML-DSA-44 (NIST security category 2).
    MlDsa44,
    /// ML-DSA-65 (NIST security category 3).
    MlDsa65,
    /// ML-DSA-87 (NIST security category 5).
    MlDsa87,
}

impl MlDsaAlgorithm {
    /// The JOSE `alg` name of this parameter set.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::MlDsaAlgorithm;
    ///
    /// assert_eq!(MlDsaAlgorithm::MlDsa65.jose_name(), "ML-DSA-65");
    /// ```
    pub fn jose_name(self) -> &'static str {
        match self {
            Self::MlDsa44 => "ML-DSA-44",
            Self::MlDsa65 => "ML-DSA-65",
            Self::MlDsa87 => "ML-DSA-87",
        }
    }

    fn from_jose_name(name: &str) -> Option<Self> {
        [Self::MlDsa44, Self::MlDsa65, Self::MlDsa87]
            .into_iter()
            .find(|algorithm| algorithm.jose_name() == name)
    }

    fn verification(self) -> &'static PqdsaVerificationAlgorithm {
        match self {
            Self::MlDsa44 => &ML_DSA_44,
            Self::MlDsa65 => &ML_DSA_65,
            Self::MlDsa87 => &ML_DSA_87,
        }
    }

    fn signing(self) -> &'static PqdsaSigningAlgorithm {
        match self {
            Self::MlDsa44 => &ML_DSA_44_SIGNING,
            Self::MlDsa65 => &ML_DSA_65_SIGNING,
            Self::MlDsa87 => &ML_DSA_87_SIGNING,
        }
    }
}

/// What is wrong with an AKP JWK passed to a `from_jwk` constructor.
///
/// Carries no key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwkProblem {
    /// The input is not a JSON object of the expected shape, or a member is an
    /// escaped or non-string value.
    NotJson,
    /// `kty` is not `AKP`.
    WrongKty,
    /// `alg` is missing or is not an ML-DSA name.
    UnknownAlg,
    /// A public import found no `pub` member.
    MissingPub,
    /// A private import found no `priv` member.
    MissingPriv,
    /// A public import received a JWK that carries `priv`.
    PrivateInPublicJwk,
    /// `use` is present and is not `sig`.
    WrongUse,
    /// `pub` or `priv` is not unpadded base64url.
    BadBase64,
}

/// Failure to build an ML-DSA key.
///
/// Messages never contain key bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MlDsaKeyError {
    /// The bytes are not a public key of this parameter set.
    #[error("not a valid {algorithm:?} public key")]
    InvalidPublicKey {
        /// The parameter set the bytes were checked against.
        algorithm: MlDsaAlgorithm,
    },
    /// The seed is not a valid 32-byte ML-DSA seed.
    #[error("not a valid {algorithm:?} seed")]
    InvalidSeed {
        /// The parameter set the seed was checked against.
        algorithm: MlDsaAlgorithm,
    },
    /// The AKP JWK is not acceptable.
    #[error("invalid AKP JWK: {0:?}")]
    InvalidJwk(JwkProblem),
    /// The `pub` of a private JWK differs from the key derived from its `priv`.
    #[error("JWK public key does not match its private key")]
    PublicKeyMismatch,
    /// The provider could not generate a key.
    #[error("key generation failed")]
    KeyGeneration,
}

/// Failure to issue a token.
#[derive(Debug, thiserror::Error)]
pub enum MlDsaSignError {
    /// The claims could not be serialized to JSON.
    #[error("claims do not serialize: {0}")]
    ClaimsSerialize(#[source] serde_json::Error),
    /// The claims serialized to something other than a JSON object.
    #[error("claims must serialize to a JSON object")]
    ClaimsNotObject,
    /// The signing primitive failed.
    #[error("signing failed")]
    Signing,
}

/// Failure to build a key set from an AKP JWK Set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum JwksError {
    /// The input is not a JSON object with a `keys` array, or exceeds 256 KiB.
    #[error("not a JWK Set")]
    NotJwkSet,
    /// A key has no `kid`, or an unusable one.
    #[error("every key of a JWK Set needs a visible ASCII `kid`")]
    BadKeyId,
    /// A key is not an acceptable ML-DSA public JWK.
    #[error(transparent)]
    Key(#[from] MlDsaKeyError),
    /// The keys do not form a valid set.
    #[error(transparent)]
    Set(#[from] KeySetError),
}

impl KeySet<MlDsaPublicKey> {
    /// Imports an AKP JWK Set (RFC 9964); every key needs a `kid`.
    ///
    /// # Errors
    ///
    /// [`JwksError`] when the set or one of its keys is unacceptable.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::{KeySet, MlDsaPublicKey};
    ///
    /// assert!(KeySet::<MlDsaPublicKey>::from_jwks(r#"{"keys":[]}"#).is_err());
    /// ```
    pub fn from_jwks(jwks: &str) -> Result<Self, JwksError> {
        let keys = jose::parse_jwk_set(jwks).ok_or(JwksError::NotJwkSet)?;
        // One more than a set holds is enough for `with_ids` to refuse it.
        let entries = keys
            .iter()
            .take(MAX_KEYS + 1)
            .map(|jwk| {
                let kid = jwk
                    .get("kid")
                    .and_then(|kid| kid.as_str())
                    .and_then(|kid| KeyId::new(kid).ok())
                    .ok_or(JwksError::BadKeyId)?;
                Ok((kid, MlDsaPublicKey::from_jwk(&jwk.to_string())?))
            })
            .collect::<Result<Vec<_>, JwksError>>()?;
        Ok(Self::with_ids(entries)?)
    }
}

/// An ML-DSA public key bound to its parameter set.
///
/// The only constructors validate the key, so a value is always usable for
/// verification.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::http::auth::{MlDsaAlgorithm, MlDsaPublicKey, MlDsaSigningKey};
///
/// let signer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44)?;
/// let raw = signer.public_key();
/// let again = MlDsaPublicKey::new(MlDsaAlgorithm::MlDsa44, raw.as_bytes())?;
/// assert_eq!(again.as_bytes(), raw.as_bytes());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct MlDsaPublicKey {
    algorithm: MlDsaAlgorithm,
    raw: Box<[u8]>,
    parsed: ParsedPublicKey,
}

impl MlDsaPublicKey {
    /// Builds a key from its raw FIPS 204 encoding or a DER `SubjectPublicKeyInfo`.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidPublicKey`] when `bytes` is not a public key of
    /// `algorithm`, including a SPKI that names another parameter set.
    pub fn new(algorithm: MlDsaAlgorithm, bytes: &[u8]) -> Result<Self, MlDsaKeyError> {
        let invalid = MlDsaKeyError::InvalidPublicKey { algorithm };
        let parsed = ParsedPublicKey::new(algorithm.verification(), bytes).map_err(|_| invalid)?;
        let raw_len = algorithm.signing().public_key_len();
        let raw = if bytes.len() == raw_len {
            bytes
        } else {
            // Only the canonical DER is accepted: the parser tolerates trailing bytes,
            // which would shift the BIT STRING tail that holds the raw key.
            let canonical = parsed.as_der().map_err(|_| invalid)?;
            if canonical.as_ref() != bytes {
                return Err(invalid);
            }
            bytes
                .len()
                .checked_sub(raw_len)
                .and_then(|start| bytes.get(start..))
                .ok_or(invalid)?
        };
        Ok(Self {
            algorithm,
            raw: raw.into(),
            parsed,
        })
    }

    /// Imports an AKP public JWK (RFC 9964): `kty` `AKP`, `alg`, and an unpadded
    /// base64url `pub`.
    ///
    /// `use`, when present, must be `sig`; other members are ignored. A JWK that
    /// carries `priv` is refused so private keys are not handed to verifiers.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidJwk`] for a malformed JWK,
    /// [`MlDsaKeyError::InvalidPublicKey`] when `pub` has the wrong size or content.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::MlDsaPublicKey;
    /// use pjson_rs::infrastructure::http::auth::{MlDsaAlgorithm, MlDsaSigningKey};
    /// use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    ///
    /// let signer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44)?;
    /// let jwk = format!(
    ///     r#"{{"kty":"AKP","alg":"ML-DSA-44","pub":"{}"}}"#,
    ///     URL_SAFE_NO_PAD.encode(signer.public_key().as_bytes()),
    /// );
    /// let key = MlDsaPublicKey::from_jwk(&jwk)?;
    /// assert_eq!(key.algorithm(), MlDsaAlgorithm::MlDsa44);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_jwk(jwk: &str) -> Result<Self, MlDsaKeyError> {
        let akp = jose::parse_public_akp(jwk).map_err(MlDsaKeyError::InvalidJwk)?;
        Self::new(akp.algorithm, &akp.public)
    }

    /// The raw FIPS 204 encoding (1312, 1952 or 2592 bytes).
    pub fn as_bytes(&self) -> &[u8] {
        &self.raw
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> MlDsaAlgorithm {
        self.algorithm
    }

    fn verify_signature(&self, message: &[u8], signature: &[u8]) -> bool {
        self.parsed.verify_sig(message, signature).is_ok()
    }
}

impl fmt::Debug for MlDsaPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MlDsaPublicKey")
            .field("algorithm", &self.algorithm)
            .field("len", &self.raw.len())
            .finish()
    }
}

/// An ML-DSA private key that issues compact JWS tokens.
///
/// It is not `Clone` and its [`Debug`](fmt::Debug) output is redacted.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::http::auth::{MlDsaAlgorithm, MlDsaSigningKey};
/// use serde_json::json;
///
/// let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &[7; 32])?;
/// let token = key.sign(&json!({ "exp": 4_102_444_800_u64 }))?;
/// assert_eq!(token.split('.').count(), 3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct MlDsaSigningKey {
    key_pair: PqdsaKeyPair,
    public: MlDsaPublicKey,
}

impl MlDsaSigningKey {
    /// Generates a fresh key from the provider's random source.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::KeyGeneration`] when the provider fails.
    pub fn generate(algorithm: MlDsaAlgorithm) -> Result<Self, MlDsaKeyError> {
        let key_pair = PqdsaKeyPair::generate(algorithm.signing())
            .map_err(|_| MlDsaKeyError::KeyGeneration)?;
        Self::from_key_pair(algorithm, key_pair)
    }

    /// Derives a key from a 32-byte seed (FIPS 204 key generation); the same seed
    /// always yields the same key.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidSeed`] when the provider rejects the seed.
    pub fn from_seed(algorithm: MlDsaAlgorithm, seed: &[u8; 32]) -> Result<Self, MlDsaKeyError> {
        let key_pair = PqdsaKeyPair::from_seed(algorithm.signing(), seed)
            .map_err(|_| MlDsaKeyError::InvalidSeed { algorithm })?;
        Self::from_key_pair(algorithm, key_pair)
    }

    /// Imports an AKP private JWK (RFC 9964): `kty` `AKP`, `alg`, and the unpadded
    /// base64url 32-byte seed in `priv`.
    ///
    /// A `pub` member is optional; when present it must equal the key derived from
    /// `priv`. The decoded seed is zeroized after use.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidJwk`], [`MlDsaKeyError::InvalidSeed`] for a seed of
    /// the wrong size, or [`MlDsaKeyError::PublicKeyMismatch`].
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::infrastructure::http::auth::MlDsaSigningKey;
    /// use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    ///
    /// let jwk = format!(
    ///     r#"{{"kty":"AKP","alg":"ML-DSA-65","priv":"{}"}}"#,
    ///     URL_SAFE_NO_PAD.encode([9u8; 32]),
    /// );
    /// let key = MlDsaSigningKey::from_jwk(&jwk)?;
    /// assert_eq!(key.public_key().as_bytes().len(), 1952);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn from_jwk(jwk: &str) -> Result<Self, MlDsaKeyError> {
        let akp = jose::parse_private_akp(jwk)?;
        let key = Self::from_seed(akp.algorithm, &akp.seed)?;
        match akp.public {
            Some(public) if public != key.public.as_bytes() => {
                Err(MlDsaKeyError::PublicKeyMismatch)
            }
            _ => Ok(key),
        }
    }

    fn from_key_pair(
        algorithm: MlDsaAlgorithm,
        key_pair: PqdsaKeyPair,
    ) -> Result<Self, MlDsaKeyError> {
        let public = MlDsaPublicKey::new(algorithm, key_pair.public_key().as_ref())?;
        Ok(Self { key_pair, public })
    }

    /// The matching public key.
    pub fn public_key(&self) -> MlDsaPublicKey {
        self.public.clone()
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> MlDsaAlgorithm {
        self.public.algorithm
    }

    /// Signs `claims` into a compact JWS with header `{"alg":"ML-DSA-xx","typ":"JWT"}`.
    ///
    /// ML-DSA signing is randomized, so two calls with the same claims differ. The
    /// caller supplies `exp`; a token without it is rejected by [`MlDsaVerifier`].
    ///
    /// # Errors
    ///
    /// [`MlDsaSignError::ClaimsNotObject`] when `claims` does not serialize to a JSON
    /// object, [`MlDsaSignError::ClaimsSerialize`] when serialization fails.
    pub fn sign<C: Serialize>(&self, claims: &C) -> Result<String, MlDsaSignError> {
        let payload = serde_json::to_vec(claims).map_err(MlDsaSignError::ClaimsSerialize)?;
        if payload.first() != Some(&b'{') {
            return Err(MlDsaSignError::ClaimsNotObject);
        }
        let signing_input = format!(
            "{}.{}",
            jose::encode_segment(jose::header_json(self.algorithm()).as_bytes()),
            jose::encode_segment(&payload),
        );
        let mut signature = vec![0; self.key_pair.algorithm().signature_len()];
        self.key_pair
            .sign(signing_input.as_bytes(), &mut signature)
            .map_err(|_| MlDsaSignError::Signing)?;
        Ok(format!(
            "{signing_input}.{}",
            jose::encode_segment(&signature)
        ))
    }
}

impl fmt::Debug for MlDsaSigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MlDsaSigningKey")
            .field("algorithm", &self.algorithm())
            .field("key", &"[redacted]")
            .finish()
    }
}

/// [`TokenVerifier`] for ML-DSA signed compact JWS tokens (RFC 9964).
///
/// `sub` (required) and `iss` (optional) become the caller's principal. When
/// tokens of several issuers are accepted, require one with
/// [`with_issuer`](Self::with_issuer) per verifier; see the [`TokenVerifier`]
/// contract.
///
/// # Verification rules
///
/// - The header `alg` must equal the selected key's algorithm exactly; there is no
///   negotiation. A named key set selects the key by the header `kid`. A `crit` header member rejects the token.
/// - Only compact JWS with three unpadded base64url segments is accepted, up to
///   16 KiB in total.
/// - The signature is checked over the first two segments before the payload is parsed.
/// - `sub` is required and becomes the caller's principal.
/// - `exp` is required. `nbf` is checked when present, `iss` and `aud` when configured.
///   The default leeway is 60 seconds.
///
/// Every failure yields the same [`TokenRejected`].
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::http::auth::{
///     JwtAuthLayer, MlDsaAlgorithm, MlDsaSigningKey, MlDsaVerifier,
/// };
/// use std::time::Duration;
///
/// let issuer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa65)?;
/// let verifier = MlDsaVerifier::new(issuer.public_key())
///     .with_issuer("pjs-auth".to_owned())
///     .with_audience("api".to_owned())
///     .with_leeway(Duration::from_secs(5));
/// let _layer = JwtAuthLayer::new(verifier);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct MlDsaVerifier {
    keys: KeyRotation<MlDsaPublicKey>,
    issuer: Option<String>,
    audience: Option<String>,
    leeway: Duration,
    clock: Arc<dyn TimeProvider>,
}

impl fmt::Debug for MlDsaVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MlDsaVerifier")
            .field("keys", &self.keys)
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("leeway", &self.leeway)
            .finish_non_exhaustive()
    }
}

impl MlDsaVerifier {
    /// Accepts tokens signed by `key`, with a 60 second leeway and no `iss` or `aud`
    /// requirement.
    pub fn new(key: MlDsaPublicKey) -> Self {
        Self::with_rotating_keys(KeyRotation::new(KeySet::single(key)))
    }

    /// Like [`new`](Self::new) with a key set selected by the token header `kid` and
    /// replaceable at runtime.
    pub fn with_rotating_keys(keys: KeyRotation<MlDsaPublicKey>) -> Self {
        Self {
            keys,
            issuer: None,
            audience: None,
            leeway: DEFAULT_LEEWAY,
            clock: Arc::new(SystemTimeProvider),
        }
    }

    /// Requires `iss` to equal `issuer` exactly.
    #[must_use]
    pub fn with_issuer(mut self, issuer: String) -> Self {
        self.issuer = Some(issuer);
        self
    }

    /// Requires `aud` (a string, or an array of strings) to contain `audience`.
    #[must_use]
    pub fn with_audience(mut self, audience: String) -> Self {
        self.audience = Some(audience);
        self
    }

    /// Sets the clock skew tolerated for `exp` and `nbf`.
    #[must_use]
    pub fn with_leeway(mut self, leeway: Duration) -> Self {
        self.leeway = leeway;
        self
    }

    /// Replaces the system clock that `exp` and `nbf` are checked against, for a
    /// trusted time source or deterministic replay.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::ports::SystemTimeProvider;
    /// use pjson_rs::infrastructure::http::auth::{MlDsaAlgorithm, MlDsaSigningKey, MlDsaVerifier};
    /// use std::sync::Arc;
    ///
    /// let issuer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44)?;
    /// let _verifier = MlDsaVerifier::new(issuer.public_key())
    ///     .with_time_provider(Arc::new(SystemTimeProvider));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_time_provider(mut self, clock: Arc<dyn TimeProvider>) -> Self {
        self.clock = clock;
        self
    }

    fn accepts(&self, token: &str) -> Option<TokenSubject> {
        let jws = jose::split_compact(token)?;
        let header = jose::parse_header(&jose::decode_segment(jws.header)?)?;
        let keys = self.keys.current();
        let key = keys.select(|| header.kid.as_deref())?;
        if header.alg != key.algorithm.jose_name() {
            return None;
        }
        let signature = jose::decode_segment(jws.signature)?;
        if !key.verify_signature(jws.signing_input.as_bytes(), &signature) {
            return None;
        }
        let payload = jose::decode_segment(jws.payload)?;
        let policy = ClaimPolicy {
            issuer: self.issuer.as_deref(),
            audience: self.audience.as_deref(),
            leeway: self.leeway,
        };
        if !jose::claims_acceptable(&payload, &policy, self.clock.now().as_second()) {
            return None;
        }
        jose::subject(&payload)
    }
}

impl TokenVerifier for MlDsaVerifier {
    fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected> {
        self.accepts(token).ok_or(TokenRejected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spki_of(key: &MlDsaPublicKey) -> Vec<u8> {
        key.parsed
            .as_der()
            .expect("canonical DER")
            .as_ref()
            .to_vec()
    }

    #[test]
    fn new_accepts_a_canonical_spki_and_exposes_the_raw_key() {
        let signer = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &[3; 32]).expect("seed");
        let raw = signer.public_key();

        let key = MlDsaPublicKey::new(MlDsaAlgorithm::MlDsa44, &spki_of(&raw)).expect("SPKI");

        assert_eq!(key.as_bytes(), raw.as_bytes());
    }

    #[test]
    fn new_rejects_an_spki_with_trailing_bytes() {
        let signer = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &[3; 32]).expect("seed");
        let mut spki = spki_of(&signer.public_key());
        spki.push(0);

        assert_eq!(
            MlDsaPublicKey::new(MlDsaAlgorithm::MlDsa44, &spki).err(),
            Some(MlDsaKeyError::InvalidPublicKey {
                algorithm: MlDsaAlgorithm::MlDsa44
            })
        );
    }
}
