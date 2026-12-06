//! Typed, size-bounded metadata about the client that owns a session.

use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Client-supplied text, truncated to [`ClientText::MAX_BYTES`].
///
/// The values come from untrusted requests and are stored with every session,
/// so the bound is enforced by construction (and again on decode).
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::aggregates::ClientText;
///
/// let text = ClientText::from("a".repeat(10_000));
/// assert_eq!(text.as_str().len(), ClientText::MAX_BYTES);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct ClientText(String);

impl ClientText {
    /// Longest stored value, in bytes.
    pub const MAX_BYTES: usize = 256;

    /// The stored text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for ClientText {
    /// Truncates on a `char` boundary and releases the excess allocation.
    fn from(mut text: String) -> Self {
        if text.len() > Self::MAX_BYTES {
            text.truncate(text.floor_char_boundary(Self::MAX_BYTES));
            text.shrink_to_fit();
        }
        Self(text)
    }
}

impl From<&str> for ClientText {
    fn from(text: &str) -> Self {
        Self(text[..text.floor_char_boundary(Self::MAX_BYTES)].to_owned())
    }
}

impl From<ClientText> for String {
    fn from(text: ClientText) -> Self {
        text.0
    }
}

/// What is known about a session's client; every part is independent and
/// optional.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::aggregates::ClientInfo;
///
/// let client = ClientInfo {
///     user_agent: Some("curl/8.0".into()),
///     ..ClientInfo::default()
/// };
/// assert!(client.label.is_none());
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientInfo {
    /// Human-readable identifier chosen by the client.
    #[serde(rename = "client_info")]
    pub label: Option<ClientText>,
    /// `User-Agent` of the originating request.
    pub user_agent: Option<ClientText>,
    /// Source address of the originating request.
    #[serde(rename = "ip_address")]
    pub ip: Option<IpAddr>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_char_boundary() {
        let long = format!("a{}", "é".repeat(ClientText::MAX_BYTES));
        for text in [
            ClientText::from(long.as_str()),
            ClientText::from(long.clone()),
        ] {
            assert_eq!(text.as_str().len(), ClientText::MAX_BYTES - 1);
            assert!(long.starts_with(text.as_str()));
        }
    }

    #[test]
    fn decode_applies_the_bound() {
        let json = serde_json::json!("x".repeat(1_000));
        let text: ClientText = serde_json::from_value(json).unwrap();
        assert_eq!(text.as_str().len(), ClientText::MAX_BYTES);
    }
}
