//! Caller identity: who owns a session and who may access it.
//!
//! Auth adapters produce a [`Principal`]; the session aggregate stores it as its
//! immutable owner and access is granted only to an equal principal.

use std::fmt;

/// Longest accepted principal name, in bytes.
const MAX_PRINCIPAL_NAME_BYTES: usize = 256;

/// Rejected principal name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InvalidPrincipalName {
    /// The name is empty.
    #[error("principal name must not be empty")]
    Empty,
    /// The name is longer than 256 bytes.
    #[error("principal name exceeds 256 bytes")]
    TooLong,
    /// The name contains a control character (Unicode Cc), a line or paragraph
    /// separator, or a bidirectional formatting character.
    #[error("principal name must not contain control characters")]
    ControlCharacter,
}

/// Name of an authenticated caller: an API key owner or a token subject.
///
/// 1 to 256 bytes without control, line-separator or bidirectional formatting
/// characters, so it is safe to log.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::principal::PrincipalName;
///
/// assert_eq!(PrincipalName::new("alice")?.as_str(), "alice");
/// assert!(PrincipalName::new("").is_err());
/// # Ok::<(), pjson_rs::domain::principal::InvalidPrincipalName>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PrincipalName(String);

impl PrincipalName {
    /// Validate `name`.
    ///
    /// # Errors
    ///
    /// [`InvalidPrincipalName`] when the name is empty, longer than 256 bytes or
    /// contains a control, line-separator or bidirectional formatting character.
    pub fn new(name: &str) -> Result<Self, InvalidPrincipalName> {
        Self::try_from(name.to_owned())
    }

    /// The validated name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_unsafe_for_logs(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}'
                | '\u{2029}'
                | '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

impl TryFrom<String> for PrincipalName {
    type Error = InvalidPrincipalName;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if name.is_empty() {
            Err(InvalidPrincipalName::Empty)
        } else if name.len() > MAX_PRINCIPAL_NAME_BYTES {
            Err(InvalidPrincipalName::TooLong)
        } else if name.chars().any(is_unsafe_for_logs) {
            Err(InvalidPrincipalName::ControlCharacter)
        } else {
            Ok(Self(name))
        }
    }
}

impl From<PrincipalName> for String {
    fn from(name: PrincipalName) -> Self {
        name.0
    }
}

impl fmt::Display for PrincipalName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How a caller proved its identity.
///
/// Part of principal equality, so an API key name and a token subject with the
/// same text are different owners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AuthScheme {
    /// A configured API key.
    ApiKey,
    /// A verified Bearer token.
    BearerToken,
}

/// What a verified Bearer token says about its bearer: the subject and, when the
/// token names one, the issuer that vouches for it.
///
/// A subject is unique only per issuer, so both take part in equality.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::principal::{PrincipalName, TokenSubject};
///
/// let alice = PrincipalName::new("alice")?;
/// let issued = TokenSubject::new(Some(PrincipalName::new("idp")?), alice.clone());
/// assert_ne!(issued, TokenSubject::from(alice));
/// # Ok::<(), pjson_rs::domain::principal::InvalidPrincipalName>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct TokenSubject {
    issuer: Option<PrincipalName>,
    subject: PrincipalName,
}

impl TokenSubject {
    /// The subject `subject` as asserted by `issuer`.
    pub fn new(issuer: Option<PrincipalName>, subject: PrincipalName) -> Self {
        Self { issuer, subject }
    }

    /// Who issued the token, if it says so.
    pub fn issuer(&self) -> Option<&PrincipalName> {
        self.issuer.as_ref()
    }

    /// Whom the token identifies.
    pub fn subject(&self) -> &PrincipalName {
        &self.subject
    }
}

impl From<PrincipalName> for TokenSubject {
    /// A subject without an issuer.
    fn from(subject: PrincipalName) -> Self {
        Self::new(None, subject)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
enum Credential {
    ApiKey(PrincipalName),
    BearerToken(TokenSubject),
}

/// A caller identified by one of the crate's auth layers.
///
/// Serde can construct it, for example when decoding a stored session. The
/// principal of a request is produced only by this crate's auth layers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct AuthenticatedPrincipal(Credential);

impl AuthenticatedPrincipal {
    #[cfg(feature = "http-server")]
    pub(crate) fn api_key(name: PrincipalName) -> Self {
        Self(Credential::ApiKey(name))
    }

    #[cfg(feature = "http-server")]
    pub(crate) fn bearer(subject: TokenSubject) -> Self {
        Self(Credential::BearerToken(subject))
    }

    /// How the caller was authenticated.
    pub fn scheme(&self) -> AuthScheme {
        match self.0 {
            Credential::ApiKey(_) => AuthScheme::ApiKey,
            Credential::BearerToken(_) => AuthScheme::BearerToken,
        }
    }

    /// The API key owner or the token subject.
    pub fn name(&self) -> &PrincipalName {
        match &self.0 {
            Credential::ApiKey(name) => name,
            Credential::BearerToken(token) => token.subject(),
        }
    }

    /// The token issuer; `None` for API keys and for tokens that name none.
    pub fn issuer(&self) -> Option<&PrincipalName> {
        match &self.0 {
            Credential::ApiKey(_) => None,
            Credential::BearerToken(token) => token.issuer(),
        }
    }
}

/// Identity of a request or of a session owner.
///
/// Callers without a PJS auth layer are [`Principal::Anonymous`] and form one
/// shared trust domain: they see each other's sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Principal {
    /// No PJS auth layer identified the caller.
    #[default]
    Anonymous,
    /// A caller whose credential was verified.
    Authenticated(AuthenticatedPrincipal),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_control_separator_and_bidi_characters() {
        let rejected = [
            '\u{0}', '\n', '\u{7F}', '\u{85}', '\u{9F}', '\u{2028}', '\u{2029}', '\u{61C}',
            '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}',
            '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ];
        for c in rejected {
            assert_eq!(
                PrincipalName::new(&format!("a{c}b")),
                Err(InvalidPrincipalName::ControlCharacter),
                "U+{:04X}",
                u32::from(c)
            );
        }
    }

    #[test]
    fn accepts_printable_unicode() {
        for name in ["alice", "Алиса", "愛", "a b", "a\u{200D}b", "\u{2065}x"] {
            assert!(PrincipalName::new(name).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn deserialization_rejects_bidi() {
        assert!(serde_json::from_str::<PrincipalName>("\"a\\u202eb\"").is_err());
    }
}
