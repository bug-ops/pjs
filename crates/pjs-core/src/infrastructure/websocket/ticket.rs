//! Single-use upgrade tickets for clients that cannot set request headers.
//!
//! A browser asks the ticket route (behind the application's auth layer) for a
//! ticket and offers it as the `pjs.ticket.<value>` subprotocol next to
//! `pjs.v1`. [`WsTicketLayer`] redeems it in front of the upgrade route, so
//! long-lived credentials stay in HTTP headers. Tickets live in process memory
//! and are stored as SHA-256 digests only.

use std::{
    collections::HashMap,
    convert::Infallible,
    fmt,
    future::Future,
    num::{NonZeroU16, NonZeroUsize},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};

use axum::{
    Extension, Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tower::{Layer, Service, ServiceExt};
use zeroize::Zeroizing;

use crate::{
    domain::principal::{AuthenticatedPrincipal, Principal},
    infrastructure::http::auth::unauthorized_response,
};

/// Subprotocol prefix that carries a ticket.
const TICKET_PREFIX: &str = "pjs.ticket.";

/// Random bytes per ticket.
const TICKET_BYTES: usize = 32;

/// Bounds on the subprotocol list of an upgrade request.
const MAX_PROTOCOL_ENTRIES: usize = 8;
const MAX_PROTOCOL_BYTES: usize = 4 * 1024;

const DEFAULT_CAPACITY: NonZeroUsize = NonZeroUsize::new(1024).unwrap();
const DEFAULT_QUOTA: NonZeroU16 = NonZeroU16::new(8).unwrap();
const MAX_TTL: Duration = Duration::from_secs(30);

/// How long an issued ticket can be redeemed: 1 to 30 seconds, 30 by default.
///
/// # Examples
///
/// ```
/// use pjson_rs::infrastructure::websocket::TicketTtl;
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

/// Most unredeemed tickets one authenticated owner may hold; 8 by default.
///
/// Anonymous issuance has no quota and is bounded by the store capacity only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TicketQuota(NonZeroU16);

impl TicketQuota {
    /// Creates a quota.
    pub fn new(tickets: NonZeroU16) -> Self {
        Self(tickets)
    }
}

impl Default for TicketQuota {
    fn default() -> Self {
        Self(DEFAULT_QUOTA)
    }
}

/// A quota larger than the capacity of its store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("ticket quota exceeds the store capacity")]
pub struct QuotaExceedsCapacity;

/// A freshly generated ticket: 43 characters of unpadded base64url.
///
/// The value is wiped on drop and never appears in `Debug` output.
pub struct WsTicket(Zeroizing<String>);

impl WsTicket {
    /// The secret to hand to the client.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for WsTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WsTicket(<redacted>)")
    }
}

/// Result of [`WsTicketStore::issue`].
#[derive(Debug)]
pub struct IssuedTicket {
    /// The secret ticket.
    pub ticket: WsTicket,
    /// How long it can be redeemed.
    pub expires_in: TicketTtl,
}

/// Why no ticket was issued. Outstanding tickets stay valid in every case.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TicketIssueError {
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
    /// The system random number generator failed.
    #[error("random number generator failed")]
    Rng(#[source] getrandom::Error),
}

type TicketDigest = [u8; 32];

struct Entry {
    deadline: Instant,
    owner: Principal,
}

#[derive(Default)]
struct Outstanding {
    tickets: HashMap<TicketDigest, Entry>,
    /// Live tickets per authenticated owner; no entry ever holds zero.
    per_owner: HashMap<AuthenticatedPrincipal, u16>,
}

impl Outstanding {
    fn release(&mut self, owner: &Principal) {
        let Principal::Authenticated(owner) = owner else {
            return;
        };
        if let Some(count) = self.per_owner.get_mut(owner) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.per_owner.remove(owner);
            }
        }
    }

    fn purge_expired(&mut self, now: Instant) {
        let expired: Vec<_> = self
            .tickets
            .extract_if(|_, entry| entry.deadline <= now)
            .collect();
        for (_, entry) in expired {
            self.release(&entry.owner);
        }
    }

    /// Time until the first ticket accepted by `of` expires.
    fn next_expiry(&self, now: Instant, of: impl Fn(&Entry) -> bool) -> Duration {
        let deadline = self
            .tickets
            .values()
            .filter(|entry| of(entry))
            .map(|entry| entry.deadline)
            .min()
            .unwrap_or(now);
        deadline.saturating_duration_since(now)
    }
}

/// Bounded, expiring, single-use tickets held in process memory.
///
/// Share one store (in an [`Arc`]) between [`create_ws_ticket_router`] and
/// [`WsTicketLayer`]. Tickets do not survive a restart and are not shared
/// between processes: several instances need sticky routing.
///
/// Expiry is measured on the monotonic clock, so wall-clock steps have no
/// effect. Like any [`Instant`], it may not advance while the system is
/// suspended.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::principal::Principal;
/// use pjson_rs::infrastructure::websocket::WsTicketStore;
///
/// let store = WsTicketStore::default();
/// let issued = store.issue(&Principal::Anonymous)?;
/// assert_eq!(issued.ticket.expose().len(), 43);
/// # Ok::<(), pjson_rs::infrastructure::websocket::TicketIssueError>(())
/// ```
pub struct WsTicketStore {
    outstanding: Mutex<Outstanding>,
    capacity: NonZeroUsize,
    ttl: TicketTtl,
    quota: TicketQuota,
}

impl Default for WsTicketStore {
    fn default() -> Self {
        Self::build(
            DEFAULT_CAPACITY,
            TicketTtl::default(),
            TicketQuota::default(),
        )
    }
}

impl fmt::Debug for WsTicketStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WsTicketStore")
            .field("capacity", &self.capacity)
            .field("ttl", &self.ttl)
            .field("quota", &self.quota)
            .finish_non_exhaustive()
    }
}

impl WsTicketStore {
    /// Creates a store; [`WsTicketStore::default`] holds 1024 tickets of 30 s
    /// with a quota of 8 per authenticated owner.
    ///
    /// # Errors
    ///
    /// [`QuotaExceedsCapacity`] if the quota is larger than the capacity.
    pub fn new(
        capacity: NonZeroUsize,
        ttl: TicketTtl,
        quota: TicketQuota,
    ) -> Result<Self, QuotaExceedsCapacity> {
        if usize::from(quota.0.get()) > capacity.get() {
            return Err(QuotaExceedsCapacity);
        }
        Ok(Self::build(capacity, ttl, quota))
    }

    fn build(capacity: NonZeroUsize, ttl: TicketTtl, quota: TicketQuota) -> Self {
        Self {
            outstanding: Mutex::default(),
            capacity,
            ttl,
            quota,
        }
    }

    /// Issues a ticket that [`WsTicketLayer`] turns back into `owner`.
    ///
    /// # Errors
    ///
    /// [`TicketIssueError`] when the owner's quota or the store is exhausted,
    /// or no randomness is available.
    pub fn issue(&self, owner: &Principal) -> Result<IssuedTicket, TicketIssueError> {
        self.issue_at(owner, Instant::now())
    }

    fn issue_at(&self, owner: &Principal, now: Instant) -> Result<IssuedTicket, TicketIssueError> {
        let mut random = Zeroizing::new([0u8; TICKET_BYTES]);
        getrandom::fill(random.as_mut()).map_err(TicketIssueError::Rng)?;
        let ticket = WsTicket(Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_ref())));
        let digest = digest(ticket.expose());

        let mut outstanding = self.outstanding.lock();
        outstanding.purge_expired(now);
        if let Principal::Authenticated(name) = owner
            && outstanding
                .per_owner
                .get(name)
                .is_some_and(|&count| count >= self.quota.0.get())
        {
            let retry_after = outstanding.next_expiry(now, |entry| entry.owner == *owner);
            return Err(TicketIssueError::QuotaExceeded { retry_after });
        }
        if outstanding.tickets.len() >= self.capacity.get() {
            let retry_after = outstanding.next_expiry(now, |_| true);
            return Err(TicketIssueError::Full { retry_after });
        }
        if let Principal::Authenticated(name) = owner {
            let count = outstanding.per_owner.entry(name.clone()).or_insert(0);
            *count = count.saturating_add(1);
        }
        outstanding.tickets.insert(
            digest,
            Entry {
                deadline: now.checked_add(self.ttl.0).unwrap_or(now),
                owner: owner.clone(),
            },
        );
        Ok(IssuedTicket {
            ticket,
            expires_in: self.ttl,
        })
    }

    /// Consumes `ticket`: the owner on the first redemption before expiry.
    fn redeem(&self, ticket: &str) -> Option<Principal> {
        self.redeem_at(ticket, Instant::now())
    }

    fn redeem_at(&self, ticket: &str, now: Instant) -> Option<Principal> {
        let digest = digest(ticket);
        let mut outstanding = self.outstanding.lock();
        let entry = outstanding.tickets.remove(&digest)?;
        outstanding.release(&entry.owner);
        (entry.deadline > now).then_some(entry.owner)
    }
}

fn digest(ticket: &str) -> TicketDigest {
    Sha256::digest(ticket.as_bytes()).into()
}

/// Router for `POST /pjs/ws/tickets`, answering
/// `{"ticket": "...", "expires_in_seconds": 30}`.
///
/// **The route does not authenticate by itself.** Wrap it in the application's
/// auth and rate-limit layers; mounted bare, anyone can obtain tickets. The
/// ticket carries the [`Principal`] the auth layer put into the request.
/// An authenticated caller over its quota gets `429`, a full store `503`, both
/// with `Retry-After`.
///
/// # Examples
///
/// ```
/// use std::sync::Arc;
/// use pjson_rs::infrastructure::http::auth::{ApiKeyAuthLayer, ApiKeyConfig};
/// use pjson_rs::infrastructure::websocket::{
///     AxumWebSocketTransport, WsTicketLayer, WsTicketStore, create_websocket_router,
///     create_ws_ticket_router,
/// };
/// use pjson_rs::domain::principal::PrincipalName;
///
/// let keys = ApiKeyConfig::new([(PrincipalName::new("alice")?, "key")])?;
/// let auth = ApiKeyAuthLayer::new(keys);
/// let store = Arc::new(WsTicketStore::default());
///
/// let app = create_websocket_router()
///     .layer(WsTicketLayer::with_header_auth(Arc::clone(&store), auth.clone()))
///     .with_state(Arc::new(AxumWebSocketTransport::new()))
///     .merge(create_ws_ticket_router(store).layer(auth));
/// # let _: axum::Router = app;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn create_ws_ticket_router(store: Arc<WsTicketStore>) -> Router {
    Router::new()
        .route("/pjs/ws/tickets", post(issue_ticket))
        .with_state(store)
}

async fn issue_ticket(
    State(store): State<Arc<WsTicketStore>>,
    principal: Option<Extension<Principal>>,
) -> Response {
    let owner = principal.map_or_default(|Extension(principal)| principal);
    match store.issue(&owner) {
        Ok(issued) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({
                "ticket": issued.ticket.expose(),
                "expires_in_seconds": issued.expires_in.as_duration().as_secs(),
            })),
        )
            .into_response(),
        Err(error) => issue_error_response(&error),
    }
}

fn issue_error_response(error: &TicketIssueError) -> Response {
    let (status, retry_after) = match error {
        TicketIssueError::QuotaExceeded { retry_after } => {
            (StatusCode::TOO_MANY_REQUESTS, Some(*retry_after))
        }
        TicketIssueError::Full { retry_after } => {
            (StatusCode::SERVICE_UNAVAILABLE, Some(*retry_after))
        }
        TicketIssueError::Rng(source) => {
            tracing::error!(error = %source, "Failed to generate a WebSocket ticket");
            (StatusCode::INTERNAL_SERVER_ERROR, None)
        }
    };
    let body = Json(serde_json::json!({ "error": error.to_string() }));
    let mut response = (status, body).into_response();
    if let Some(retry_after) = retry_after {
        let seconds = retry_after.as_millis().div_ceil(1000).max(1);
        let seconds = u64::try_from(seconds).unwrap_or(u64::MAX);
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    }
    response
}

/// Header-authentication stand-in of [`WsTicketLayer::tickets_only`]: answers
/// every request without a ticket with `401`.
#[derive(Debug, Clone, Copy)]
pub struct RejectAll;

/// Service produced by [`RejectAll`].
#[derive(Debug, Clone, Copy)]
pub struct RejectService;

impl<S> Layer<S> for RejectAll {
    type Service = RejectService;

    fn layer(&self, _inner: S) -> Self::Service {
        RejectService
    }
}

impl Service<Request<Body>> for RejectService {
    type Response = Response;
    type Error = Infallible;
    type Future = std::future::Ready<Result<Response, Infallible>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _request: Request<Body>) -> Self::Future {
        std::future::ready(Ok(unauthorized_response()))
    }
}

/// Layer for the upgrade route that authenticates by ticket.
///
/// A request offering one `pjs.ticket.<value>` subprotocol is forwarded with the
/// ticket owner's [`Principal`] in its extensions, once; an unknown, expired or
/// used ticket gets `401`, as do two ticket entries or a subprotocol list over
/// 8 entries or 4 KiB. The ticket is removed from the request before it is
/// forwarded. A request without a ticket goes to the header-auth layer, or gets
/// `401` with [`Self::tickets_only`].
#[derive(Debug, Clone)]
pub struct WsTicketLayer<L = RejectAll> {
    store: Arc<WsTicketStore>,
    fallback: L,
}

impl WsTicketLayer {
    /// Accepts tickets only, which suits browser clients; native clients that
    /// send headers are refused.
    pub fn tickets_only(store: Arc<WsTicketStore>) -> Self {
        Self {
            store,
            fallback: RejectAll,
        }
    }
}

impl<L> WsTicketLayer<L> {
    /// Accepts a ticket or, for requests without one, whatever `layer` accepts,
    /// so one route serves browser and native clients.
    pub fn with_header_auth(store: Arc<WsTicketStore>, layer: L) -> Self {
        Self {
            store,
            fallback: layer,
        }
    }
}

impl<S: Clone, L: Layer<S>> Layer<S> for WsTicketLayer<L> {
    type Service = WsTicketService<S, L::Service>;

    fn layer(&self, inner: S) -> Self::Service {
        WsTicketService {
            store: Arc::clone(&self.store),
            fallback: self.fallback.layer(inner.clone()),
            inner,
        }
    }
}

/// Service produced by [`WsTicketLayer`].
#[derive(Debug, Clone)]
pub struct WsTicketService<S, F> {
    store: Arc<WsTicketStore>,
    inner: S,
    fallback: F,
}

/// What the subprotocol list of an upgrade request offers.
enum Offer {
    NoTicket,
    Ticket {
        ticket: Zeroizing<String>,
        others: String,
    },
    Invalid,
}

fn offer(headers: &HeaderMap) -> Offer {
    let mut ticket = None;
    let mut others = Vec::new();
    let mut entries = 0usize;
    let mut bytes = 0usize;
    for value in headers.get_all(header::SEC_WEBSOCKET_PROTOCOL) {
        bytes = bytes.saturating_add(value.len());
        let Ok(list) = value.to_str() else {
            return Offer::Invalid;
        };
        if bytes > MAX_PROTOCOL_BYTES {
            return Offer::Invalid;
        }
        for entry in list.split(',').map(str::trim) {
            entries += 1;
            if entries > MAX_PROTOCOL_ENTRIES {
                return Offer::Invalid;
            }
            match entry.strip_prefix(TICKET_PREFIX) {
                Some(value) if ticket.is_none() => ticket = Some(Zeroizing::new(value.to_owned())),
                Some(_) => return Offer::Invalid,
                None => others.push(entry),
            }
        }
    }
    match ticket {
        None => Offer::NoTicket,
        Some(ticket) => Offer::Ticket {
            ticket,
            others: others.join(", "),
        },
    }
}

/// Replaces the subprotocol list with `others`, keeping a non-empty list so the
/// upgrade handler still sees that `pjs.v1` was not offered.
fn strip_ticket(headers: &mut HeaderMap, others: &str) {
    let others = HeaderValue::from_str(others)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| HeaderValue::from_static("pjs.ticket"));
    headers.insert(header::SEC_WEBSOCKET_PROTOCOL, others);
}

impl<S, F> Service<Request<Body>> for WsTicketService<S, F>
where
    S: Service<Request<Body>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
    F: Service<Request<Body>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    F::Future: Send,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    // Readiness of the chosen service is awaited by `oneshot` in `call`.
    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: Request<Body>) -> Self::Future {
        match offer(request.headers()) {
            Offer::NoTicket => Box::pin(self.fallback.clone().oneshot(request)),
            Offer::Ticket { ticket, others } => match self.store.redeem(&ticket) {
                Some(owner) => {
                    strip_ticket(request.headers_mut(), &others);
                    request.extensions_mut().insert(owner);
                    Box::pin(self.inner.clone().oneshot(request))
                }
                None => Box::pin(std::future::ready(Ok(unauthorized_response()))),
            },
            Offer::Invalid => Box::pin(std::future::ready(Ok(unauthorized_response()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::principal::PrincipalName;

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    fn user(name: &str) -> Principal {
        Principal::Authenticated(AuthenticatedPrincipal::api_key(
            PrincipalName::new(name).unwrap(),
        ))
    }

    fn store(capacity: usize, quota: u16) -> (WsTicketStore, Instant) {
        let store = WsTicketStore::new(
            NonZeroUsize::new(capacity).unwrap(),
            TicketTtl::new(Duration::from_secs(10)).unwrap(),
            TicketQuota::new(NonZeroU16::new(quota).unwrap()),
        )
        .unwrap();
        (store, Instant::now())
    }

    #[test]
    fn test_ticket_is_single_use_and_returns_its_owner() {
        let (store, t0) = store(4, 2);
        let issued = store.issue_at(&user("a"), t0).unwrap();
        assert_eq!(store.redeem_at(issued.ticket.expose(), t0), Some(user("a")));
        assert_eq!(store.redeem_at(issued.ticket.expose(), t0), None);
    }

    #[test]
    fn test_expired_ticket_is_rejected_and_one_just_before_expiry_is_not() {
        let (store, t0) = store(4, 2);
        let early = store.issue_at(&Principal::Anonymous, t0).unwrap();
        let late = store.issue_at(&Principal::Anonymous, t0).unwrap();
        assert!(
            store
                .redeem_at(early.ticket.expose(), at(t0, 9_999))
                .is_some()
        );
        assert_eq!(store.redeem_at(late.ticket.expose(), at(t0, 10_000)), None);
    }

    #[test]
    fn test_deadline_overflow_fails_closed() {
        let (store, t0) = store(4, 2);
        let mut now = t0;
        for shift in (0..=63u32).rev() {
            if let Some(later) = now.checked_add(Duration::from_secs(1u64 << shift)) {
                now = later;
            }
        }
        assert!(now.checked_add(Duration::from_secs(10)).is_none());
        let issued = store.issue_at(&Principal::Anonymous, now).unwrap();
        assert_eq!(store.redeem_at(issued.ticket.expose(), now), None);
    }

    #[test]
    fn test_full_store_keeps_existing_tickets_and_recovers_after_expiry() {
        let (store, t0) = store(1, 1);
        let first = store.issue_at(&Principal::Anonymous, t0).unwrap();
        assert!(matches!(
            store.issue_at(&Principal::Anonymous, at(t0, 4_000)),
            Err(TicketIssueError::Full { retry_after }) if retry_after == Duration::from_secs(6)
        ));
        assert!(
            store
                .redeem_at(first.ticket.expose(), at(t0, 4_000))
                .is_some()
        );
        store
            .issue_at(&Principal::Anonymous, at(t0, 4_000))
            .unwrap();
        store
            .issue_at(&Principal::Anonymous, at(t0, 20_000))
            .unwrap();
    }

    #[test]
    fn test_quota_applies_per_authenticated_owner() {
        let (store, t0) = store(8, 1);
        store.issue_at(&user("a"), t0).unwrap();
        assert!(matches!(
            store.issue_at(&user("a"), t0),
            Err(TicketIssueError::QuotaExceeded { .. })
        ));
        store.issue_at(&user("b"), t0).unwrap();
        for _ in 0..3 {
            store.issue_at(&Principal::Anonymous, t0).unwrap();
        }
    }

    #[test]
    fn test_owner_counts_are_removed_on_redemption_and_expiry() {
        let (store, t0) = store(8, 2);
        let redeemed = store.issue_at(&user("a"), t0).unwrap();
        store.issue_at(&user("b"), t0).unwrap();
        store.redeem_at(redeemed.ticket.expose(), t0).unwrap();
        store
            .issue_at(&Principal::Anonymous, at(t0, 10_000))
            .unwrap();
        assert!(store.outstanding.lock().per_owner.is_empty());
    }

    #[test]
    fn test_quota_above_capacity_is_rejected() {
        let result = WsTicketStore::new(
            NonZeroUsize::MIN,
            TicketTtl::default(),
            TicketQuota::default(),
        );
        assert_eq!(result.unwrap_err(), QuotaExceedsCapacity);
    }

    #[test]
    fn test_offer_bounds_and_stripping() {
        let headers = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::SEC_WEBSOCKET_PROTOCOL,
                HeaderValue::from_str(value).unwrap(),
            );
            headers
        };
        assert!(matches!(offer(&HeaderMap::new()), Offer::NoTicket));
        assert!(matches!(offer(&headers("pjs.v1")), Offer::NoTicket));
        assert!(matches!(
            offer(&headers("pjs.ticket.a, pjs.ticket.b")),
            Offer::Invalid
        ));
        assert!(matches!(offer(&headers(&"x,".repeat(8))), Offer::Invalid));
        assert!(matches!(offer(&headers(&"x".repeat(4097))), Offer::Invalid));

        let mut request = headers("pjs.v1, pjs.ticket.secret");
        let Offer::Ticket { ticket, others } = offer(&request) else {
            panic!("expected a ticket");
        };
        assert_eq!(ticket.as_str(), "secret");
        strip_ticket(&mut request, &others);
        assert_eq!(request[header::SEC_WEBSOCKET_PROTOCOL], "pjs.v1");
    }
}
