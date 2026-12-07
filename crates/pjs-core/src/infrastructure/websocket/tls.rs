//! TLS trust configuration of the WebSocket client.
//!
//! `wss://` connections use rustls with an explicitly chosen `aws-lc-rs`
//! provider (`X25519MLKEM768` offered first) and TLS 1.3 only, the only version
//! with ML-KEM key exchange. Certificate verification cannot be disabled.

use rustls::{
    ClientConfig, RootCertStore,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, pem::PemObject},
    version::TLS13,
};
use std::sync::Arc;

use crate::error::BoxError;

/// Where the client takes TLS trust anchors from.
///
/// Ignored for `ws://` URLs.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum TrustRoots {
    /// The operating system's root store, loaded on the first `wss` connection.
    #[default]
    Platform,
    /// Exactly the caller's anchors; the platform store is not consulted.
    Custom(CustomRoots),
}

/// A non-empty, parsed set of trust anchors, e.g. a private certificate
/// authority.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::CustomRoots;
///
/// assert!(CustomRoots::from_pem(b"").is_err());
/// ```
#[derive(Debug, Clone)]
pub struct CustomRoots(Arc<RootCertStore>);

impl CustomRoots {
    /// Builds the set from DER-encoded certificates.
    ///
    /// # Errors
    ///
    /// [`TrustRootsError::Empty`] without any certificate,
    /// [`TrustRootsError::InvalidCertificate`] if one of them cannot be used as
    /// a trust anchor.
    pub fn from_der<I>(certificates: I) -> Result<Self, TrustRootsError>
    where
        I: IntoIterator,
        I::Item: Into<Vec<u8>>,
    {
        let mut store = RootCertStore::empty();
        for certificate in certificates {
            store
                .add(CertificateDer::from(certificate.into()))
                .map_err(|e| TrustRootsError::InvalidCertificate(Box::new(e)))?;
        }
        if store.is_empty() {
            return Err(TrustRootsError::Empty);
        }
        Ok(Self(Arc::new(store)))
    }

    /// Builds the set from every `CERTIFICATE` block of a PEM document.
    ///
    /// # Errors
    ///
    /// [`TrustRootsError::InvalidPem`] for a malformed document, otherwise the
    /// errors of [`Self::from_der`].
    pub fn from_pem(pem: &[u8]) -> Result<Self, TrustRootsError> {
        let certificates = CertificateDer::pem_slice_iter(pem)
            .map(|certificate| certificate.map(|der| der.to_vec()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| TrustRootsError::InvalidPem(Box::new(e)))?;
        Self::from_der(certificates)
    }
}

/// Why the client's trust anchors or TLS configuration could not be built.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TrustRootsError {
    /// No certificate was supplied.
    #[error("no trust anchor supplied")]
    Empty,
    /// The PEM document is malformed.
    #[error("invalid PEM document")]
    InvalidPem(#[source] BoxError),
    /// A certificate cannot be used as a trust anchor.
    #[error("invalid trust anchor certificate")]
    InvalidCertificate(#[source] BoxError),
    /// The platform store yielded no usable certificate.
    #[error("no usable certificate in the platform root store")]
    NoPlatformRoots,
    /// The TLS configuration could not be assembled.
    #[error("TLS configuration failed")]
    Configuration(#[source] BoxError),
}

/// Builds the rustls configuration for `roots`. Blocking: loading the platform
/// store reads files or calls into the operating system.
pub(super) fn client_config(roots: &TrustRoots) -> Result<Arc<ClientConfig>, TrustRootsError> {
    let store = match roots {
        TrustRoots::Platform => platform_roots()?,
        TrustRoots::Custom(custom) => Arc::clone(&custom.0),
    };
    let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_protocol_versions(&[&TLS13])
        .map_err(|e| TrustRootsError::Configuration(Box::new(e)))?
        .with_root_certificates(store)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn platform_roots() -> Result<Arc<RootCertStore>, TrustRootsError> {
    let loaded = rustls_native_certs::load_native_certs();
    for error in &loaded.errors {
        tracing::warn!(%error, "Failed to load a platform root certificate");
    }
    let mut store = RootCertStore::empty();
    store.add_parsable_certificates(loaded.certs);
    if store.is_empty() {
        return Err(TrustRootsError::NoPlatformRoots);
    }
    Ok(Arc::new(store))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_invalid_or_missing_anchors_are_rejected() {
        assert!(matches!(
            CustomRoots::from_der(Vec::<Vec<u8>>::new()),
            Err(TrustRootsError::Empty)
        ));
        assert!(matches!(
            CustomRoots::from_der([vec![0u8; 8]]),
            Err(TrustRootsError::InvalidCertificate(_))
        ));
        assert!(matches!(
            CustomRoots::from_pem(b"-----BEGIN CERTIFICATE-----\n!!!\n"),
            Err(TrustRootsError::InvalidPem(_))
        ));
    }
}
