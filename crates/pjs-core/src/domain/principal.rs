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
    /// separator, a format character (Unicode Cf) or a default-ignorable code
    /// point, other than U+200C and U+200D.
    #[error("principal name must not contain control or invisible characters")]
    ControlCharacter,
}

/// Name of an authenticated caller: an API key owner or a token subject.
///
/// 1 to 256 bytes without control characters (Cc), line or paragraph
/// separators, format characters (Cf: bidirectional marks, zero-width space,
/// soft hyphen, BOM, tag characters and the like) or default-ignorable code
/// points (variation selectors, Hangul fillers, the combining grapheme joiner
/// and the like), so it is safe to log and two distinct names do not render
/// identically through such characters. An emoji written with a variation
/// selector (U+FE0F) is therefore refused. The zero-width joiner and non-joiner
/// (U+200D, U+200C) are the exception: some scripts and emoji sequences need them
/// and they are accepted in any position, so names that differ only by those
/// characters can still render alike. Visually similar printable characters
/// (homoglyphs) are not checked.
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
    /// contains a control, line-separator or invisible character (see the type
    /// docs).
    pub fn new(name: &str) -> Result<Self, InvalidPrincipalName> {
        Self::try_from(name.to_owned())
    }

    /// The validated name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Rejects `Cc` controls, line and paragraph separators, and every `Cf` or
/// `Default_Ignorable_Code_Point` character except ZWNJ (U+200C) and ZWJ
/// (U+200D), which scripts and emoji sequences need. The ranges are those of
/// Unicode 18.0.
fn is_unsafe_for_logs(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{115F}'..='\u{1160}'
                | '\u{17B4}'..='\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'
                | '\u{200E}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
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
        for name in ["alice", "Алиса", "愛", "a b", "a\u{200D}b"] {
            assert!(PrincipalName::new(name).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn rejects_every_invisible_range_at_its_boundaries() {
        let ranges: [(u32, u32); 26] = [
            (0xAD, 0xAD),
            (0x34F, 0x34F),
            (0x600, 0x605),
            (0x61C, 0x61C),
            (0x6DD, 0x6DD),
            (0x70F, 0x70F),
            (0x890, 0x891),
            (0x8E2, 0x8E2),
            (0x115F, 0x1160),
            (0x17B4, 0x17B5),
            (0x180B, 0x180F),
            (0x200B, 0x200B),
            (0x200E, 0x200F),
            (0x2028, 0x202E),
            (0x2060, 0x206F),
            (0x3164, 0x3164),
            (0xFE00, 0xFE0F),
            (0xFEFF, 0xFEFF),
            (0xFFA0, 0xFFA0),
            (0xFFF0, 0xFFFB),
            (0x110BD, 0x110BD),
            (0x110CD, 0x110CD),
            (0x13430, 0x1343F),
            (0x1BCA0, 0x1BCA3),
            (0x1D173, 0x1D17A),
            (0xE0000, 0xE0FFF),
        ];
        for (first, last) in ranges {
            for code in [first, last] {
                let c = char::from_u32(code).expect("valid scalar value");
                assert_eq!(
                    PrincipalName::new(&format!("admin{c}")),
                    Err(InvalidPrincipalName::ControlCharacter),
                    "U+{code:04X}"
                );
            }
        }
    }

    #[test]
    fn accepts_characters_next_to_invisible_ranges() {
        for code in [
            0xAC, 0xAE, 0x34E, 0x350, 0x5FF, 0x606, 0x61B, 0x61D, 0x6DC, 0x6DE, 0x70E, 0x710,
            0x88F, 0x892, 0x8E1, 0x8E3, 0x115E, 0x1161, 0x17B3, 0x17B6, 0x180A, 0x1810, 0x200A,
            0x2010, 0x2027, 0x202F, 0x205F, 0x2070, 0x3163, 0x3165, 0xFDFF, 0xFE10, 0xFEFE, 0xFF00,
            0xFF9F, 0xFFA1, 0xFFEF, 0xFFFC, 0x110BC, 0x110BE, 0x110CC, 0x110CE, 0x1342F, 0x13440,
            0x1BC9F, 0x1BCA4, 0x1D172, 0x1D17B, 0xDFFFF, 0xE1000,
        ] {
            let c = char::from_u32(code).expect("valid scalar value");
            assert!(PrincipalName::new(&format!("a{c}")).is_ok(), "U+{code:04X}");
        }
    }

    #[test]
    fn accepts_zero_width_joiners() {
        for name in ["a\u{200C}b", "a\u{200D}b", "\u{1F468}\u{200D}\u{1F469}"] {
            assert!(PrincipalName::new(name).is_ok(), "{name:?}");
        }
    }

    #[test]
    fn deserialization_rejects_bidi() {
        assert!(serde_json::from_str::<PrincipalName>("\"a\\u202eb\"").is_err());
    }
}
