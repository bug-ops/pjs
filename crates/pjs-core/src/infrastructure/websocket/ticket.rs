//! Single-use upgrade tickets for clients that cannot set request headers.
//!
//! A browser asks the ticket route (behind the application's auth layer) for a
//! ticket and offers it as the `pjs.ticket.<value>` subprotocol next to
//! `pjs.v1`. [`WsTicketLayer`] redeems it in front of the upgrade route, so
//! long-lived credentials stay in HTTP headers. Tickets are kept by a
//! [`TicketStore`], which sees SHA-256 digests only; [`WsTicketStore`] is the
//! in-process one.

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
    domain::{
        ports::ticket_store::{
            TicketDigest, TicketInsertError, TicketStore, TicketStoreUnavailable, TicketTtl,
        },
        principal::{AuthenticatedPrincipal, Principal},
    },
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

/// Longest wait for one [`TicketStore`] call. The upgrade is not authenticated
/// yet when it is redeemed, so a hung backend must not collect requests.
const STORE_DEADLINE: Duration = Duration::from_secs(5);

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

/// A ticket a store has accepted.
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
    /// The ticket store failed.
    #[error(transparent)]
    Unavailable(TicketStoreUnavailable),
}

impl From<TicketInsertError> for TicketIssueError {
    fn from(error: TicketInsertError) -> Self {
        match error {
            TicketInsertError::QuotaExceeded { retry_after } => Self::QuotaExceeded { retry_after },
            TicketInsertError::Full { retry_after } => Self::Full { retry_after },
            TicketInsertError::Unavailable(source) => Self::Unavailable(source),
        }
    }
}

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

/// Bounded, expiring, single-use tickets held in process memory: the default
/// [`TicketStore`].
///
/// Share one store (in an [`Arc`]) between [`create_ws_ticket_router`] and
/// [`WsTicketLayer`]. Tickets do not survive a restart and are not shared
/// between processes: several instances need sticky routing, or a
/// [`TicketStore`] over a shared backend.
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
        let (ticket, digest) = generate()?;
        let expires_in = self.insert_at(digest, owner.clone(), now)?;
        Ok(IssuedTicket { ticket, expires_in })
    }

    fn insert_at(
        &self,
        digest: TicketDigest,
        owner: Principal,
        now: Instant,
    ) -> Result<TicketTtl, TicketInsertError> {
        let mut outstanding = self.outstanding.lock();
        outstanding.purge_expired(now);
        // A repeated digest replaces its entry, so the limits apply only to what
        // it adds. The old entry stays until the insert is accepted.
        let replaced = outstanding.tickets.get(&digest).map(|entry| &entry.owner);
        let adds_entry = replaced.is_none();
        let adds_to_owner = replaced != Some(&owner);
        if adds_to_owner
            && let Principal::Authenticated(name) = &owner
            && outstanding
                .per_owner
                .get(name)
                .is_some_and(|&count| count >= self.quota.0.get())
        {
            let retry_after = outstanding.next_expiry(now, |entry| entry.owner == owner);
            return Err(TicketInsertError::QuotaExceeded { retry_after });
        }
        if adds_entry && outstanding.tickets.len() >= self.capacity.get() {
            let retry_after = outstanding.next_expiry(now, |_| true);
            return Err(TicketInsertError::Full { retry_after });
        }
        if let Principal::Authenticated(name) = &owner {
            let count = outstanding.per_owner.entry(name.clone()).or_insert(0);
            *count = count.saturating_add(1);
        }
        let entry = Entry {
            deadline: now.checked_add(self.ttl.as_duration()).unwrap_or(now),
            owner,
        };
        if let Some(replaced) = outstanding.tickets.insert(digest, entry) {
            outstanding.release(&replaced.owner);
        }
        Ok(self.ttl)
    }

    fn consume_at(&self, digest: TicketDigest, now: Instant) -> Option<Principal> {
        let mut outstanding = self.outstanding.lock();
        let entry = outstanding.tickets.remove(&digest)?;
        outstanding.release(&entry.owner);
        (entry.deadline > now).then_some(entry.owner)
    }
}

impl TicketStore for WsTicketStore {
    async fn insert(
        &self,
        digest: TicketDigest,
        owner: Principal,
    ) -> Result<TicketTtl, TicketInsertError> {
        self.insert_at(digest, owner, Instant::now())
    }

    async fn consume(
        &self,
        digest: TicketDigest,
    ) -> Result<Option<Principal>, TicketStoreUnavailable> {
        Ok(self.consume_at(digest, Instant::now()))
    }
}

fn digest(ticket: &str) -> TicketDigest {
    TicketDigest::from_sha256(Sha256::digest(ticket.as_bytes()).into())
}

fn generate() -> Result<(WsTicket, TicketDigest), TicketIssueError> {
    let mut random = Zeroizing::new([0u8; TICKET_BYTES]);
    getrandom::fill(random.as_mut()).map_err(TicketIssueError::Rng)?;
    let ticket = WsTicket(Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_ref())));
    let digest = digest(ticket.expose());
    Ok((ticket, digest))
}

/// Gives up on a store call after [`STORE_DEADLINE`].
async fn within_deadline<T, E: From<TicketStoreUnavailable>>(
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    tokio::time::timeout(STORE_DEADLINE, call)
        .await
        .unwrap_or_else(|elapsed| Err(TicketStoreUnavailable::new(elapsed).into()))
}

/// Router for `POST /pjs/ws/tickets`, answering
/// `{"ticket": "...", "expires_in_seconds": 30}`.
///
/// **The route does not authenticate by itself.** Wrap it in the application's
/// auth and rate-limit layers; mounted bare, anyone can obtain tickets. The
/// ticket carries the [`Principal`] the auth layer put into the request.
/// An authenticated caller over its quota gets `429`, a full store `503`, both
/// with `Retry-After`; a store that fails or takes over 5 s gets `503` without
/// it.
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
pub fn create_ws_ticket_router<T: TicketStore + 'static>(store: Arc<T>) -> Router {
    Router::new()
        .route("/pjs/ws/tickets", post(issue_ticket::<T>))
        .with_state(store)
}

async fn issue_into<T: TicketStore>(
    store: &T,
    owner: Principal,
) -> Result<IssuedTicket, TicketIssueError> {
    let (ticket, digest) = generate()?;
    let expires_in = within_deadline(store.insert(digest, owner)).await?;
    Ok(IssuedTicket { ticket, expires_in })
}

async fn issue_ticket<T: TicketStore>(
    State(store): State<Arc<T>>,
    principal: Option<Extension<Principal>>,
) -> Response {
    let owner = principal.map_or_default(|Extension(principal)| principal);
    match issue_into(store.as_ref(), owner).await {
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
        TicketIssueError::Unavailable(source) => {
            log_unavailable(source);
            (StatusCode::SERVICE_UNAVAILABLE, None)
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

fn log_unavailable(error: &TicketStoreUnavailable) {
    tracing::error!(
        error = error as &dyn std::error::Error,
        "WebSocket ticket store failed"
    );
}

fn unavailable_response(error: &TicketStoreUnavailable) -> Response {
    log_unavailable(error);
    let body = Json(serde_json::json!({ "error": error.to_string() }));
    (StatusCode::SERVICE_UNAVAILABLE, body).into_response()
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
/// 8 entries or 4 KiB. If the store fails or takes over 5 s the answer is `503`
/// and nothing is forwarded. The ticket is removed from the request before it is
/// forwarded. A request without a ticket goes to the header-auth layer, or gets
/// `401` with [`Self::tickets_only`].
#[derive(Debug)]
pub struct WsTicketLayer<L = RejectAll, T = WsTicketStore> {
    store: Arc<T>,
    fallback: L,
}

impl<L: Clone, T> Clone for WsTicketLayer<L, T> {
    fn clone(&self) -> Self {
        Self {
            store: Arc::clone(&self.store),
            fallback: self.fallback.clone(),
        }
    }
}

impl<T: TicketStore> WsTicketLayer<RejectAll, T> {
    /// Accepts tickets only, which suits browser clients; native clients that
    /// send headers are refused.
    pub fn tickets_only(store: Arc<T>) -> Self {
        Self {
            store,
            fallback: RejectAll,
        }
    }
}

impl<L, T: TicketStore> WsTicketLayer<L, T> {
    /// Accepts a ticket or, for requests without one, whatever `layer` accepts,
    /// so one route serves browser and native clients.
    pub fn with_header_auth(store: Arc<T>, layer: L) -> Self {
        Self {
            store,
            fallback: layer,
        }
    }
}

impl<S: Clone, L: Layer<S>, T> Layer<S> for WsTicketLayer<L, T> {
    type Service = WsTicketService<S, L::Service, T>;

    fn layer(&self, inner: S) -> Self::Service {
        WsTicketService {
            store: Arc::clone(&self.store),
            fallback: self.fallback.layer(inner.clone()),
            inner,
        }
    }
}

/// Service produced by [`WsTicketLayer`].
#[derive(Debug)]
pub struct WsTicketService<S, F, T = WsTicketStore> {
    store: Arc<T>,
    inner: S,
    fallback: F,
}

impl<S: Clone, F: Clone, T> Clone for WsTicketService<S, F, T> {
    fn clone(&self) -> Self {
        Self {
            store: Arc::clone(&self.store),
            inner: self.inner.clone(),
            fallback: self.fallback.clone(),
        }
    }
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

impl<S, F, T> Service<Request<Body>> for WsTicketService<S, F, T>
where
    T: TicketStore + 'static,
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
            Offer::Ticket { ticket, others } => {
                let digest = digest(&ticket);
                let store = Arc::clone(&self.store);
                let inner = self.inner.clone();
                Box::pin(async move {
                    match within_deadline(store.consume(digest)).await {
                        Ok(Some(owner)) => {
                            strip_ticket(request.headers_mut(), &others);
                            request.extensions_mut().insert(owner);
                            inner.oneshot(request).await
                        }
                        Ok(None) => Ok(unauthorized_response()),
                        Err(error) => Ok(unavailable_response(&error)),
                    }
                })
            }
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

    fn redeem_at(store: &WsTicketStore, ticket: &str, now: Instant) -> Option<Principal> {
        store.consume_at(digest(ticket), now)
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
        assert_eq!(
            redeem_at(&store, issued.ticket.expose(), t0),
            Some(user("a"))
        );
        assert_eq!(redeem_at(&store, issued.ticket.expose(), t0), None);
    }

    #[test]
    fn test_expired_ticket_is_rejected_and_one_just_before_expiry_is_not() {
        let (store, t0) = store(4, 2);
        let early = store.issue_at(&Principal::Anonymous, t0).unwrap();
        let late = store.issue_at(&Principal::Anonymous, t0).unwrap();
        assert!(redeem_at(&store, early.ticket.expose(), at(t0, 9_999)).is_some());
        assert_eq!(
            redeem_at(&store, late.ticket.expose(), at(t0, 10_000)),
            None
        );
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
        assert_eq!(redeem_at(&store, issued.ticket.expose(), now), None);
    }

    #[test]
    fn test_full_store_keeps_existing_tickets_and_recovers_after_expiry() {
        let (store, t0) = store(1, 1);
        let first = store.issue_at(&Principal::Anonymous, t0).unwrap();
        assert!(matches!(
            store.issue_at(&Principal::Anonymous, at(t0, 4_000)),
            Err(TicketIssueError::Full { retry_after }) if retry_after == Duration::from_secs(6)
        ));
        assert!(redeem_at(&store, first.ticket.expose(), at(t0, 4_000)).is_some());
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
        redeem_at(&store, redeemed.ticket.expose(), t0).unwrap();
        store
            .issue_at(&Principal::Anonymous, at(t0, 10_000))
            .unwrap();
        assert!(store.outstanding.lock().per_owner.is_empty());
    }

    #[test]
    fn test_repeated_insert_of_one_digest_counts_once() {
        let (store, t0) = store(8, 2);
        let digest = digest("repeated");
        store.insert_at(digest, user("a"), t0).unwrap();
        store.insert_at(digest, user("a"), t0).unwrap();
        store.issue_at(&user("a"), t0).unwrap();
        store.insert_at(digest, user("b"), t0).unwrap();
        store.issue_at(&user("a"), t0).unwrap();
        store
            .issue_at(&Principal::Anonymous, at(t0, 10_000))
            .unwrap();
        assert!(store.outstanding.lock().per_owner.is_empty());
    }

    #[test]
    fn test_repeated_insert_is_not_refused_at_the_quota_or_capacity_limit() {
        for owner in [user("a"), Principal::Anonymous] {
            let (store, t0) = store(1, 1);
            let digest = digest("repeated");
            store.insert_at(digest, owner.clone(), t0).unwrap();
            store.insert_at(digest, owner.clone(), t0).unwrap();
            assert!(store.issue_at(&owner, t0).is_err());
            assert_eq!(store.consume_at(digest, t0), Some(owner));
        }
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

    struct Offline;

    impl TicketStore for Offline {
        async fn insert(
            &self,
            _digest: TicketDigest,
            _owner: Principal,
        ) -> Result<TicketTtl, TicketInsertError> {
            Err(TicketStoreUnavailable::new("secret backend detail").into())
        }

        async fn consume(
            &self,
            _digest: TicketDigest,
        ) -> Result<Option<Principal>, TicketStoreUnavailable> {
            Err(TicketStoreUnavailable::new("secret backend detail"))
        }
    }

    /// An adapter other than [`WsTicketStore`] over state several instances share.
    struct Shared(Arc<WsTicketStore>);

    impl TicketStore for Shared {
        async fn insert(
            &self,
            digest: TicketDigest,
            owner: Principal,
        ) -> Result<TicketTtl, TicketInsertError> {
            self.0.insert(digest, owner).await
        }

        async fn consume(
            &self,
            digest: TicketDigest,
        ) -> Result<Option<Principal>, TicketStoreUnavailable> {
            self.0.consume(digest).await
        }
    }

    fn upgrade_with(ticket: &str) -> Request<Body> {
        Request::get("/ws")
            .header(
                header::SEC_WEBSOCKET_PROTOCOL,
                format!("pjs.v1, {TICKET_PREFIX}{ticket}"),
            )
            .body(Body::empty())
            .unwrap()
    }

    /// Answers `200` with the principal the ticket layer attached.
    async fn echo_owner(request: Request<Body>) -> Result<Response, Infallible> {
        let owner = request.extensions().get::<Principal>().cloned();
        Ok(Json(owner).into_response())
    }

    async fn body(response: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn test_shared_store_redeems_on_another_instance_exactly_once() {
        let state = WsTicketStore::new(
            DEFAULT_CAPACITY,
            TicketTtl::new(Duration::from_secs(5)).unwrap(),
            TicketQuota::default(),
        );
        let state = Arc::new(state.unwrap());
        let issuer = create_ws_ticket_router(Arc::new(Shared(Arc::clone(&state))))
            .layer(Extension(user("a")));
        let redeemer = WsTicketLayer::tickets_only(Arc::new(Shared(state)))
            .layer(tower::service_fn(echo_owner));

        let request = Request::post("/pjs/ws/tickets")
            .body(Body::empty())
            .unwrap();
        let issued = body(issuer.oneshot(request).await.unwrap()).await;
        assert_eq!(issued["expires_in_seconds"], 5);
        let ticket = issued["ticket"].as_str().unwrap();

        let first = redeemer
            .clone()
            .oneshot(upgrade_with(ticket))
            .await
            .unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(body(first).await, serde_json::to_value(user("a")).unwrap());
        let second = redeemer.oneshot(upgrade_with(ticket)).await.unwrap();
        assert_eq!(second.status(), StatusCode::UNAUTHORIZED);
    }

    /// A backend that never answers.
    struct Stalled;

    impl TicketStore for Stalled {
        async fn insert(
            &self,
            _digest: TicketDigest,
            _owner: Principal,
        ) -> Result<TicketTtl, TicketInsertError> {
            std::future::pending().await
        }

        async fn consume(
            &self,
            _digest: TicketDigest,
        ) -> Result<Option<Principal>, TicketStoreUnavailable> {
            std::future::pending().await
        }
    }

    /// Both routes over `store` answer `503` without `Retry-After`, although the
    /// header layer behind the ticket layer would let everything through.
    async fn assert_both_routes_unavailable<T: TicketStore + 'static>(store: Arc<T>) {
        let issuer = create_ws_ticket_router(Arc::clone(&store));
        let redeemer = WsTicketLayer::with_header_auth(store, tower::layer::util::Identity::new())
            .layer(tower::service_fn(echo_owner));
        let request = Request::post("/pjs/ws/tickets")
            .body(Body::empty())
            .unwrap();

        let responses = [
            issuer.oneshot(request).await.unwrap(),
            redeemer.oneshot(upgrade_with("x")).await.unwrap(),
        ];
        for response in responses {
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert!(!response.headers().contains_key(header::RETRY_AFTER));
            assert_eq!(
                body(response).await,
                serde_json::json!({ "error": "ticket store is unavailable" })
            );
        }
    }

    #[tokio::test]
    async fn test_failing_store_refuses_issuance_and_upgrade_without_fallback() {
        assert_both_routes_unavailable(Arc::new(Offline)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn test_stalled_store_is_abandoned_and_refused() {
        tokio::time::timeout(
            Duration::from_secs(60),
            assert_both_routes_unavailable(Arc::new(Stalled)),
        )
        .await
        .expect("a stalled store call is not bounded");
    }
}
