//! What the WebSocket client puts into, and requires of, the upgrade request:
//! header credentials, their transport policy, the handshake deadline and the
//! typed causes of a refused connection.

use std::{fmt, net::IpAddr, time::Duration};

use tokio_tungstenite::tungstenite::http::{
    HeaderValue,
    header::{AUTHORIZATION, HeaderName, InvalidHeaderValue},
};
use url::{Host, Url};
use zeroize::Zeroizing;

use super::tls::TrustRootsError;
use crate::{config::ConfigError, error::BoxError};

/// Longest accepted secret, in bytes (post-quantum JWTs are several KiB).
const MAX_SECRET_BYTES: usize = 16 * 1024;

/// Header the server's API key layer reads; the server-side constant lives in
/// the `http-server` feature, which the client does not require.
const API_KEY_HEADER: HeaderName = HeaderName::from_static("x-pjs-api-key");

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// A secret sent in an upgrade header: 1 to 16 KiB of visible ASCII.
///
/// The value is wiped on drop and never appears in `Debug` output.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::SecretToken;
///
/// let token = SecretToken::new("s3cret".to_owned())?;
/// assert!(!format!("{token:?}").contains("s3cret"));
/// assert!(SecretToken::new("line\r\nbreak".to_owned()).is_err());
/// # Ok::<(), pjson_rs::infrastructure::websocket::SecretTokenError>(())
/// ```
#[derive(Clone)]
pub struct SecretToken(Zeroizing<String>);

impl SecretToken {
    /// Validates `secret`.
    ///
    /// # Errors
    ///
    /// [`SecretTokenError`] if it is empty, longer than 16 KiB or contains
    /// anything but visible ASCII (so no whitespace, CR or LF).
    pub fn new(secret: String) -> Result<Self, SecretTokenError> {
        let secret = Zeroizing::new(secret);
        if secret.is_empty() {
            Err(SecretTokenError::Empty)
        } else if secret.len() > MAX_SECRET_BYTES {
            Err(SecretTokenError::TooLong)
        } else if !secret.bytes().all(|byte| byte.is_ascii_graphic()) {
            Err(SecretTokenError::InvalidCharacter)
        } else {
            Ok(Self(secret))
        }
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretToken(<redacted>)")
    }
}

/// Rejected [`SecretToken`] value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SecretTokenError {
    /// The secret is empty.
    #[error("secret must not be empty")]
    Empty,
    /// The secret is longer than 16 KiB.
    #[error("secret exceeds 16 KiB")]
    TooLong,
    /// The secret contains whitespace, a control or a non-ASCII byte.
    #[error("secret must consist of visible ASCII characters")]
    InvalidCharacter,
}

/// Credential the client sends with every upgrade request.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::{PjsWebSocketClient, SecretToken, UpgradeCredential};
///
/// let token = SecretToken::new("key".to_owned())?;
/// let client = PjsWebSocketClient::new("wss://example.com/ws")?
///     .with_credential(UpgradeCredential::ApiKey(token));
/// # let _ = client;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum UpgradeCredential {
    /// Sent as `Authorization: Bearer <token>`.
    Bearer(SecretToken),
    /// Sent as `X-PJS-API-Key: <key>`.
    ApiKey(SecretToken),
}

impl UpgradeCredential {
    /// The header carrying this credential, its value marked sensitive.
    pub(super) fn header(&self) -> Result<(HeaderName, HeaderValue), InvalidHeaderValue> {
        let (name, value) = match self {
            Self::Bearer(token) => (
                AUTHORIZATION,
                Zeroizing::new(format!("Bearer {}", token.0.as_str())),
            ),
            Self::ApiKey(token) => (API_KEY_HEADER, token.0.clone()),
        };
        let mut value = HeaderValue::from_str(&value)?;
        value.set_sensitive(true);
        Ok((name, value))
    }
}

/// Which connections may carry an [`UpgradeCredential`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CredentialTransport {
    /// `wss://`, or `ws://` to a loopback address or `localhost`.
    #[default]
    TlsOrLoopback,
    /// Any URL, including clear text over the network.
    AllowPlaintext,
}

impl CredentialTransport {
    pub(super) fn permits(self, url: &Url) -> bool {
        self == Self::AllowPlaintext || url.scheme() == "wss" || is_loopback(url)
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => IpAddr::V6(ip).to_canonical().is_loopback(),
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Deadline for TCP connect, TLS handshake and WebSocket upgrade together.
///
/// Always positive; the default is 30 seconds.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::ConnectTimeout;
/// use std::time::Duration;
///
/// assert!(ConnectTimeout::new(Duration::from_secs(5)).is_ok());
/// assert!(ConnectTimeout::new(Duration::ZERO).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectTimeout(Duration);

impl ConnectTimeout {
    /// Creates a connect deadline.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::MustBePositive`] for a zero duration.
    pub fn new(timeout: Duration) -> Result<Self, ConfigError> {
        if timeout.is_zero() {
            return Err(ConfigError::MustBePositive {
                section: "websocket.client",
                field: "connect_timeout",
            });
        }
        Ok(Self(timeout))
    }

    /// The deadline as a plain duration.
    pub fn as_duration(self) -> Duration {
        self.0
    }
}

impl Default for ConnectTimeout {
    fn default() -> Self {
        Self(DEFAULT_CONNECT_TIMEOUT)
    }
}

/// Client-side causes of [`Error::ConnectionFailed`](crate::Error::ConnectionFailed),
/// reachable by downcasting its source.
///
/// Failures reported by the peer or the transport (an HTTP error status, a
/// missing `pjs.v1` selection, a refused TCP connection) keep the
/// `tungstenite` error as the source instead.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConnectError {
    /// A credential would travel in clear text; see [`CredentialTransport`].
    #[error("refusing to send a credential over plaintext to a non-loopback host")]
    PlaintextCredential,
    /// The credential is not a valid header value.
    #[error("invalid credential header")]
    InvalidCredential(#[source] BoxError),
    /// The TLS configuration could not be built.
    #[error("TLS setup failed")]
    TlsSetup(#[source] TrustRootsError),
    /// The TLS handshake failed, e.g. on an untrusted certificate.
    #[error("TLS handshake failed")]
    TlsHandshake(#[source] BoxError),
    /// The handshake did not complete within the [`ConnectTimeout`].
    #[error("handshake did not complete within {0:?}")]
    TimedOut(Duration),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_credential_transport_permits_tls_and_loopback_only() {
        let permits =
            |url: &str| CredentialTransport::TlsOrLoopback.permits(&Url::parse(url).unwrap());
        for url in [
            "wss://example.com/ws",
            "ws://127.0.0.2/ws",
            "ws://[::1]/ws",
            "ws://[::ffff:127.0.0.1]/ws",
            "ws://LOCALHOST/ws",
        ] {
            assert!(permits(url), "{url}");
        }
        for url in ["ws://192.0.2.1/ws", "ws://localhost.example.com/ws"] {
            assert!(!permits(url), "{url}");
        }
    }

    #[test]
    fn test_secret_token_bounds() {
        assert!(SecretToken::new("a".repeat(MAX_SECRET_BYTES)).is_ok());
        for (secret, error) in [
            (String::new(), SecretTokenError::Empty),
            ("a".repeat(MAX_SECRET_BYTES + 1), SecretTokenError::TooLong),
            ("a b".to_owned(), SecretTokenError::InvalidCharacter),
            ("é".to_owned(), SecretTokenError::InvalidCharacter),
        ] {
            assert_eq!(SecretToken::new(secret).unwrap_err(), error);
        }
    }

    #[test]
    fn test_credential_headers_are_sensitive() {
        let token = SecretToken::new("k".to_owned()).unwrap();
        let (name, value) = UpgradeCredential::Bearer(token).header().unwrap();
        assert_eq!(name, AUTHORIZATION);
        assert_eq!(value.to_str().unwrap(), "Bearer k");
        assert!(value.is_sensitive());
    }
}
