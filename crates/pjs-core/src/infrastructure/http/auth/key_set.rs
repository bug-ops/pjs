//! Verification key sets selected by the token header `kid`, replaceable at runtime.
//!
//! Both token adapters hold a [`KeyRotation`], so an issuer can rotate keys without
//! rebuilding the router. Fetching a remote key set is left to the application.

use parking_lot::RwLock;
use std::{collections::HashSet, fmt, sync::Arc};

/// Largest number of keys in one [`KeySet`].
pub(super) const MAX_KEYS: usize = 32;

/// Longest accepted key id, in bytes.
const MAX_KEY_ID_BYTES: usize = 128;

mod sealed {
    pub trait Sealed {}
}

/// A key that a [`KeySet`] can hold.
///
/// Sealed: implemented for the key types of the bundled token adapters.
pub trait VerificationKey: sealed::Sealed + Send + Sync + 'static {
    /// Class of algorithms the key serves; one set holds one family.
    type Family: Copy + Eq + fmt::Debug + Send + Sync;

    /// The family of this key.
    fn family(&self) -> Self::Family;
}

#[cfg(feature = "http-auth-jwt")]
impl sealed::Sealed for jsonwebtoken::DecodingKey {}

#[cfg(feature = "http-auth-jwt")]
impl VerificationKey for jsonwebtoken::DecodingKey {
    type Family = jsonwebtoken::AlgorithmFamily;

    fn family(&self) -> Self::Family {
        jsonwebtoken::DecodingKey::family(self)
    }
}

#[cfg(feature = "http-auth-ml-dsa")]
impl sealed::Sealed for super::MlDsaPublicKey {}

#[cfg(feature = "http-auth-ml-dsa")]
impl VerificationKey for super::MlDsaPublicKey {
    type Family = ();

    fn family(&self) -> Self::Family {}
}

/// Rejected key id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("key id must be 1 to 128 visible ASCII characters")]
pub struct InvalidKeyId;

/// Value of a token header `kid`: 1 to 128 visible ASCII characters.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::http::auth::KeyId;
///
/// assert_eq!(KeyId::new("2026-12")?.as_str(), "2026-12");
/// assert!(KeyId::new("with space").is_err());
/// # Ok::<(), pjson_rs::infrastructure::http::auth::InvalidKeyId>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyId(Box<str>);

impl KeyId {
    /// Validate `id`.
    ///
    /// # Errors
    ///
    /// [`InvalidKeyId`] when `id` is empty, too long or not visible ASCII.
    pub fn new(id: &str) -> Result<Self, InvalidKeyId> {
        let valid = (1..=MAX_KEY_ID_BYTES).contains(&id.len())
            && id.bytes().all(|byte| byte.is_ascii_graphic());
        valid.then(|| Self(id.into())).ok_or(InvalidKeyId)
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Rejected [`KeySet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeySetError {
    /// No key was supplied.
    #[error("a key set must not be empty")]
    Empty,
    /// More than 32 keys were supplied.
    #[error("a key set holds at most 32 keys")]
    TooMany,
    /// Two keys share one id.
    #[error("key ids must be unique")]
    DuplicateId,
    /// The keys belong to different algorithm families.
    #[error("all keys of a set must belong to one algorithm family")]
    MixedFamilies,
}

/// The keys serve a different algorithm family than the verifier expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("key set belongs to a different algorithm family")]
pub struct KeyFamilyMismatch;

enum Keys<K> {
    Single(K),
    Named(Vec<(KeyId, K)>),
}

/// A non-empty, bounded set of verification keys of one algorithm family.
///
/// A [`single`](KeySet::single) unnamed key verifies every token. A named set
/// selects the key whose id equals the token header `kid` and rejects a token
/// without one; keys are never tried one after another.
pub struct KeySet<K: VerificationKey> {
    keys: Keys<K>,
    family: K::Family,
}

impl<K: VerificationKey> KeySet<K> {
    /// A set of one unnamed key that matches every token.
    pub fn single(key: K) -> Self {
        let family = key.family();
        Self {
            keys: Keys::Single(key),
            family,
        }
    }

    /// A set of keys selected by `kid`.
    ///
    /// # Errors
    ///
    /// [`KeySetError`] when the set is empty, holds more than 32 keys, repeats an
    /// id or mixes algorithm families.
    pub fn with_ids(entries: impl IntoIterator<Item = (KeyId, K)>) -> Result<Self, KeySetError> {
        let entries: Vec<_> = entries.into_iter().take(MAX_KEYS + 1).collect();
        if entries.len() > MAX_KEYS {
            return Err(KeySetError::TooMany);
        }
        let family = entries.first().ok_or(KeySetError::Empty)?.1.family();
        let mut seen = HashSet::new();
        if !entries.iter().all(|(id, _)| seen.insert(id)) {
            return Err(KeySetError::DuplicateId);
        }
        if entries.iter().any(|(_, key)| key.family() != family) {
            return Err(KeySetError::MixedFamilies);
        }
        Ok(Self {
            keys: Keys::Named(entries),
            family,
        })
    }

    /// The key for a token whose header carries `kid`.
    #[cfg(any(feature = "http-auth-jwt", feature = "http-auth-ml-dsa"))]
    pub(super) fn select<'a>(&self, kid: impl FnOnce() -> Option<&'a str>) -> Option<&K> {
        match &self.keys {
            Keys::Single(key) => Some(key),
            Keys::Named(entries) => {
                let kid = kid()?;
                entries
                    .iter()
                    .find(|(id, _)| id.as_str() == kid)
                    .map(|(_, key)| key)
            }
        }
    }

    #[cfg(feature = "http-auth-jwt")]
    pub(super) fn family(&self) -> K::Family {
        self.family
    }

    #[cfg(feature = "http-auth-jwt")]
    pub(super) fn is_named(&self) -> bool {
        matches!(self.keys, Keys::Named(_))
    }

    #[cfg(feature = "http-auth-jwt")]
    pub(super) fn keys(&self) -> impl Iterator<Item = &K> {
        let (single, named) = match &self.keys {
            Keys::Single(key) => (Some(key), [].as_slice()),
            Keys::Named(entries) => (None, entries.as_slice()),
        };
        single.into_iter().chain(named.iter().map(|(_, key)| key))
    }

    fn len(&self) -> usize {
        match &self.keys {
            Keys::Single(_) => 1,
            Keys::Named(entries) => entries.len(),
        }
    }
}

impl<K: VerificationKey> fmt::Debug for KeySet<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeySet")
            .field("keys", &self.len())
            .field("family", &self.family)
            .finish()
    }
}

/// Shared handle to the current [`KeySet`] of a verifier.
///
/// Clones share one set. Verifications that start after [`replace`](Self::replace)
/// returns use only the new set; one already running may finish with the old one.
pub struct KeyRotation<K: VerificationKey> {
    current: Arc<RwLock<Arc<KeySet<K>>>>,
}

impl<K: VerificationKey> KeyRotation<K> {
    /// A handle holding `keys`.
    pub fn new(keys: KeySet<K>) -> Self {
        Self {
            current: Arc::new(RwLock::new(Arc::new(keys))),
        }
    }

    /// Swap the set for all clones of this handle.
    ///
    /// # Errors
    ///
    /// [`KeyFamilyMismatch`] when `keys` belongs to another family than the current
    /// set; the current set stays.
    pub fn replace(&self, keys: KeySet<K>) -> Result<(), KeyFamilyMismatch> {
        let mut current = self.current.write();
        if current.family != keys.family {
            return Err(KeyFamilyMismatch);
        }
        *current = Arc::new(keys);
        Ok(())
    }

    #[cfg(any(feature = "http-auth-jwt", feature = "http-auth-ml-dsa"))]
    pub(super) fn current(&self) -> Arc<KeySet<K>> {
        self.current.read().clone()
    }
}

impl<K: VerificationKey> Clone for KeyRotation<K> {
    fn clone(&self) -> Self {
        Self {
            current: self.current.clone(),
        }
    }
}

impl<K: VerificationKey> fmt::Debug for KeyRotation<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.current.read().fmt(f)
    }
}
