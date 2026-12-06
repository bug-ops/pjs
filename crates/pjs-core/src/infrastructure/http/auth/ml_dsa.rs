//! ML-DSA (FIPS 204, RFC 9964) token verification and signing.

use super::{TokenRejected, TokenVerifier};
use serde::Serialize;
use std::time::Duration;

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
    /// The JOSE `alg` name for this parameter set.
    pub fn jose_name(self) -> &'static str {
        todo!("#811")
    }
}

/// Problem found while importing an AKP JWK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwkProblem {
    /// The input is not a JSON object.
    NotJson,
    /// `kty` is not `AKP`.
    WrongKty,
    /// `alg` is not an ML-DSA name.
    UnknownAlg,
    /// `pub` is missing.
    MissingPub,
    /// `priv` is missing.
    MissingPriv,
    /// A public import received a JWK carrying `priv`.
    PrivateInPublicJwk,
    /// `use` is present and is not `sig`.
    WrongUse,
    /// `pub` or `priv` is not unpadded base64url.
    BadBase64,
}

/// Failure to build an ML-DSA key.
#[derive(Debug, thiserror::Error)]
pub enum MlDsaKeyError {
    /// The public key bytes do not match the parameter set.
    #[error("invalid {algorithm:?} public key")]
    InvalidPublicKey {
        /// The expected parameter set.
        algorithm: MlDsaAlgorithm,
    },
    /// The seed is not a valid 32-byte ML-DSA seed.
    #[error("invalid {algorithm:?} seed")]
    InvalidSeed {
        /// The expected parameter set.
        algorithm: MlDsaAlgorithm,
    },
    /// The JWK is not a valid AKP key.
    #[error("invalid JWK: {0:?}")]
    InvalidJwk(JwkProblem),
    /// The JWK `pub` does not match the key derived from `priv`.
    #[error("JWK public key does not match the private key")]
    PublicKeyMismatch,
}

/// Failure to sign a token.
#[derive(Debug, thiserror::Error)]
pub enum MlDsaSignError {
    /// The claims did not serialize.
    #[error("claims do not serialize: {0}")]
    ClaimsSerialize(#[source] serde_json::Error),
    /// The claims serialized to something other than a JSON object.
    #[error("claims must serialize to a JSON object")]
    ClaimsNotObject,
    /// The signing primitive failed.
    #[error("signing failed")]
    Signing,
}

/// ML-DSA public key bound to its parameter set.
#[derive(Debug, Clone)]
pub struct MlDsaPublicKey {
    algorithm: MlDsaAlgorithm,
    bytes: Vec<u8>,
}

impl MlDsaPublicKey {
    /// Build from raw FIPS 204 bytes or a DER SPKI.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidPublicKey`] when the bytes do not match `algorithm`.
    pub fn new(_algorithm: MlDsaAlgorithm, _bytes: &[u8]) -> Result<Self, MlDsaKeyError> {
        todo!("#811")
    }

    /// Import an AKP public JWK.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidJwk`] or [`MlDsaKeyError::InvalidPublicKey`].
    pub fn from_jwk(_jwk: &str) -> Result<Self, MlDsaKeyError> {
        todo!("#811")
    }

    /// Raw FIPS 204 encoding.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The parameter set.
    pub fn algorithm(&self) -> MlDsaAlgorithm {
        self.algorithm
    }
}

/// ML-DSA private key that issues compact JWS tokens.
pub struct MlDsaSigningKey {
    algorithm: MlDsaAlgorithm,
}

impl std::fmt::Debug for MlDsaSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MlDsaSigningKey")
            .field("algorithm", &self.algorithm)
            .field("key", &"[redacted]")
            .finish()
    }
}

impl MlDsaSigningKey {
    /// Generate a fresh key.
    ///
    /// # Errors
    ///
    /// Fails only when the RNG or provider fails.
    pub fn generate(_algorithm: MlDsaAlgorithm) -> Result<Self, MlDsaKeyError> {
        todo!("#811")
    }

    /// Derive a key from a 32-byte seed.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidSeed`] when the seed is not 32 bytes.
    pub fn from_seed(_algorithm: MlDsaAlgorithm, _seed: &[u8]) -> Result<Self, MlDsaKeyError> {
        todo!("#811")
    }

    /// Import an AKP private JWK.
    ///
    /// # Errors
    ///
    /// [`MlDsaKeyError::InvalidJwk`], [`MlDsaKeyError::InvalidSeed`] or
    /// [`MlDsaKeyError::PublicKeyMismatch`].
    pub fn from_jwk(_jwk: &str) -> Result<Self, MlDsaKeyError> {
        todo!("#811")
    }

    /// The matching public key.
    pub fn public_key(&self) -> MlDsaPublicKey {
        todo!("#811")
    }

    /// The parameter set.
    pub fn algorithm(&self) -> MlDsaAlgorithm {
        self.algorithm
    }

    /// Sign `claims` as a compact JWS.
    ///
    /// # Errors
    ///
    /// [`MlDsaSignError::ClaimsNotObject`] when `claims` is not a JSON object.
    pub fn sign<C: Serialize>(&self, _claims: &C) -> Result<String, MlDsaSignError> {
        todo!("#811")
    }
}

/// [`TokenVerifier`] for ML-DSA signed compact JWS tokens.
#[derive(Debug, Clone)]
pub struct MlDsaVerifier {
    key: MlDsaPublicKey,
    issuer: Option<String>,
    audience: Option<String>,
    leeway: Duration,
}

impl MlDsaVerifier {
    /// Verify tokens signed by `key`.
    pub fn new(key: MlDsaPublicKey) -> Self {
        Self {
            key,
            issuer: None,
            audience: None,
            leeway: Duration::from_secs(60),
        }
    }

    /// Require this exact `iss`.
    #[must_use]
    pub fn with_issuer(mut self, issuer: String) -> Self {
        self.issuer = Some(issuer);
        self
    }

    /// Require this `aud`.
    #[must_use]
    pub fn with_audience(mut self, audience: String) -> Self {
        self.audience = Some(audience);
        self
    }

    /// Clock skew tolerated for `exp` and `nbf`.
    #[must_use]
    pub fn with_leeway(mut self, leeway: Duration) -> Self {
        self.leeway = leeway;
        self
    }
}

impl TokenVerifier for MlDsaVerifier {
    fn verify(&self, _token: &str) -> Result<(), TokenRejected> {
        let _ = (&self.key, &self.issuer, &self.audience, &self.leeway);
        todo!("#811")
    }
}
