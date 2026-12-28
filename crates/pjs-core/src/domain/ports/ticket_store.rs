//! Port: hold single-use WebSocket upgrade tickets.
//!
//! A deployment with several instances implements [`TicketStore`] over a shared
//! backend, so a ticket issued by one instance can be redeemed on another. The
//! crate ships one in-process adapter, `WsTicketStore`.
//!
//! The port is statically dispatched like the `gat_port!` traits, but declared
//! by hand because callers need typed errors rather than `DomainError`.

use std::{error::Error, fmt, future::Future, time::Duration};

use crate::domain::principal::Principal;

const MAX_TTL: Duration = Duration::from_secs(30);

/// How long an issued ticket can be redeemed: 1 to 30 seconds, 30 by default.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::ports::TicketTtl;
///
/// assert!(TicketTtl::new(std::time::Duration::from_secs(5)).is_ok());
/// assert!(TicketTtl::new(std::time::Duration::from_secs(31)).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TicketTtl(Duration);

impl TicketTtl {
    /// Creates a time-to-live.
    ///
    /// # Errors
    ///
    /// [`TicketTtlOutOfRange`] outside 1 to 30 seconds.
    pub fn new(ttl: Duration) -> Result<Self, TicketTtlOutOfRange> {
        if ttl < Duration::from_secs(1) || ttl > MAX_TTL {
            return Err(TicketTtlOutOfRange);
        }
        Ok(Self(ttl))
    }

    /// The time-to-live as a plain duration.
    pub fn as_duration(self) -> Duration {
        self.0
    }
}

impl Default for TicketTtl {
    fn default() -> Self {
        Self(MAX_TTL)
    }
}

/// A [`TicketTtl`] outside 1 to 30 seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("ticket time-to-live must be between 1 and 30 seconds")]
pub struct TicketTtlOutOfRange;

/// SHA-256 digest of a ticket, the only form in which a store sees one.
///
/// Only this crate creates digests, so a store is never handed a ticket itself.
/// Test an adapter through `create_ws_ticket_router` and `WsTicketLayer`, which
/// create them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TicketDigest([u8; 32]);

impl TicketDigest {
    #[cfg(feature = "websocket-server")]
    pub(crate) fn from_sha256(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    /// The digest bytes, to key a backend entry with.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for TicketDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TicketDigest(..)")
    }
}

/// The store could not complete an operation, so its outcome is unknown.
///
/// The server refuses the request: no ticket is handed out and no upgrade is
/// let through. The source is logged and never sent to the client.
#[derive(Debug, thiserror::Error)]
#[error("ticket store is unavailable")]
pub struct TicketStoreUnavailable(#[source] Box<dyn Error + Send + Sync>);

impl TicketStoreUnavailable {
    /// Wraps the failure of the backend.
    pub fn new(source: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self(source.into())
    }
}

/// Why a store did not keep a ticket. Outstanding tickets stay valid in every
/// case.
#[derive(Debug, thiserror::Error)]
pub enum TicketInsertError {
    /// The authenticated owner already holds as many tickets as its quota allows.
    #[error("ticket quota of the caller is exhausted")]
    QuotaExceeded {
        /// Until the owner's oldest ticket expires.
        retry_after: Duration,
    },
    /// The store holds as many tickets as its capacity allows.
    #[error("ticket store is full")]
    Full {
        /// Until the oldest ticket expires.
        retry_after: Duration,
    },
    /// The backend failed.
    #[error(transparent)]
    Unavailable(#[from] TicketStoreUnavailable),
}

/// Port for expiring, single-use tickets that bind a digest to a [`Principal`].
///
/// # Contract
///
/// Implementors must guarantee, across every instance that shares the backend:
///
/// - **Single use.** `consume` reads and removes an entry in one atomic step: of
///   any number of concurrent calls for one digest at most one gets the owner.
/// - **Expiry.** An entry is never returned once the time-to-live that `insert`
///   reported for it has passed.
/// - **Identity.** `consume` returns exactly the owner given to `insert`.
/// - **Bounds.** The number of outstanding entries is limited
///   ([`TicketInsertError::Full`]), and so is the number held by one
///   authenticated owner ([`TicketInsertError::QuotaExceeded`]). Anonymous
///   callers have no quota.
/// - **Bounded waiting.** Both operations end with
///   [`TicketStoreUnavailable`] instead of waiting on a backend forever. The
///   server also drops a call after 5 s and refuses the request, so a dropped
///   future must leave the backend consistent.
/// - **Repeated insert.** The server never inserts a digest twice. An adapter
///   that does, for example by retrying, keeps one entry, counted against the
///   owner of the latest insert only.
///
/// Callers may assume that a ticket is redeemable only if `insert` returned
/// `Ok`, and must treat every error as a refusal.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::ports::{
///     TicketDigest, TicketInsertError, TicketStore, TicketStoreUnavailable, TicketTtl,
/// };
/// use pjson_rs::domain::principal::Principal;
///
/// /// A backend that is down: every ticket is refused.
/// struct Offline;
///
/// impl TicketStore for Offline {
///     async fn insert(
///         &self,
///         _digest: TicketDigest,
///         _owner: Principal,
///     ) -> Result<TicketTtl, TicketInsertError> {
///         Err(TicketStoreUnavailable::new("offline").into())
///     }
///
///     async fn consume(
///         &self,
///         _digest: TicketDigest,
///     ) -> Result<Option<Principal>, TicketStoreUnavailable> {
///         Err(TicketStoreUnavailable::new("offline"))
///     }
/// }
/// ```
pub trait TicketStore: Send + Sync {
    /// Keeps `digest` for `owner` and reports how long it can be consumed.
    fn insert(
        &self,
        digest: TicketDigest,
        owner: Principal,
    ) -> impl Future<Output = Result<TicketTtl, TicketInsertError>> + Send;

    /// Removes `digest` and returns its owner; `None` if it is unknown, expired
    /// or already consumed.
    fn consume(
        &self,
        digest: TicketDigest,
    ) -> impl Future<Output = Result<Option<Principal>, TicketStoreUnavailable>> + Send;
}
