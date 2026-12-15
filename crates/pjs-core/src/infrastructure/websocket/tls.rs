//! TLS trust configuration of the WebSocket client.
//!
//! `wss://` connections use rustls with an explicitly chosen `aws-lc-rs`
//! provider (`X25519MLKEM768` offered first) and TLS 1.3 only, the only version
//! with ML-KEM key exchange. Certificate verification cannot be disabled.

use rustls::{
    ClientConfig, NamedGroup, RootCertStore,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, pem::PemObject},
    version::TLS13,
};
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_tungstenite::MaybeTlsStream;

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

/// Which key exchange groups the client accepts for `wss://` connections.
///
/// Ignored for `ws://` URLs.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::{KeyExchange, PjsWebSocketClient};
///
/// let client = PjsWebSocketClient::new("wss://internal.example/ws")?
///     .with_key_exchange(KeyExchange::RequirePostQuantum);
/// # let _ = client;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyExchange {
    /// Offers `X25519MLKEM768` first and still accepts the classical groups of
    /// the provider, so a server without ML-KEM support is connected to with a
    /// classical key exchange. The fallback is logged at `warn` level.
    #[default]
    PreferPostQuantum,
    /// Offers `X25519MLKEM768` only: a server that does not select it is
    /// refused, so recorded traffic is never protected by a classical key
    /// exchange alone.
    ///
    /// A refusal surfaces as a failed connection whose source is
    /// [`ConnectError::TlsHandshake`](super::ConnectError::TlsHandshake),
    /// wrapping a `handshake_failure` alert. The alert does not say why the
    /// server refused, so the client cannot tell a missing ML-KEM group from
    /// another handshake failure.
    RequirePostQuantum,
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

/// Builds the rustls configuration for `roots` and `key_exchange`. Blocking:
/// loading the platform store reads files or calls into the operating system.
pub(super) fn client_config(
    roots: &TrustRoots,
    key_exchange: KeyExchange,
) -> Result<Arc<ClientConfig>, TrustRootsError> {
    let store = match roots {
        TrustRoots::Platform => platform_roots()?,
        TrustRoots::Custom(custom) => Arc::clone(&custom.0),
    };
    let mut provider = aws_lc_rs::default_provider();
    match key_exchange {
        KeyExchange::PreferPostQuantum => {}
        KeyExchange::RequirePostQuantum => {
            provider.kx_groups = vec![aws_lc_rs::kx_group::X25519MLKEM768];
        }
    }
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&TLS13])
        .map_err(|e| TrustRootsError::Configuration(Box::new(e)))?
        .with_root_certificates(store)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn is_post_quantum(group: NamedGroup) -> bool {
    matches!(
        group,
        NamedGroup::X25519MLKEM768 | NamedGroup::secp256r1MLKEM768
    )
}

/// Logs at `warn` level when a connection that completed the upgrade in
/// [`KeyExchange::PreferPostQuantum`] mode negotiated a classical key exchange.
///
/// Carries only the group name: no URL, host or credential.
pub(super) fn warn_on_classical_fallback(
    stream: &MaybeTlsStream<TcpStream>,
    key_exchange: KeyExchange,
) {
    let MaybeTlsStream::Rustls(tls) = stream else {
        return;
    };
    if key_exchange != KeyExchange::PreferPostQuantum {
        return;
    }
    let Some(group) = tls
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .map(|group| group.name())
    else {
        return;
    };
    if !is_post_quantum(group) {
        tracing::warn!(
            ?group,
            "wss connection negotiated a classical key exchange; recorded traffic is exposed to a future quantum computer"
        );
    }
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
    fn test_only_ml_kem_hybrids_count_as_post_quantum() {
        assert!(is_post_quantum(NamedGroup::X25519MLKEM768));
        assert!(is_post_quantum(NamedGroup::secp256r1MLKEM768));
        assert!(!is_post_quantum(NamedGroup::X25519));
        assert!(!is_post_quantum(NamedGroup::secp256r1));
    }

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
