//! Prometheus recorder management.
//!
//! The recorder is a process-global singleton. This module installs it, renders
//! it for the `/metrics` endpoint, and provides the request-latency middleware
//! that every pjs router builder applies as its outermost layer.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    extract::{MatchedPath, Request, State},
    http::Method,
    middleware::Next,
    response::Response,
};
use dashmap::DashMap;
use metrics::{Counter, Histogram, SharedString};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use parking_lot::{Mutex, RwLock};

use crate::{
    application::queries::StatsScope,
    domain::ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
    infrastructure::http::{
        axum_adapter::{PjsAppState, PjsError},
        handlers::health::query_system_stats,
        streaming::StreamFormat,
    },
};

static RECORDER: OnceLock<PrometheusHandle> = OnceLock::new();
static INSTALL: Mutex<()> = Mutex::new(());
/// Completed passes of the upkeep thread, kept beside [`RECORDER`] so a test
/// can observe that installing the recorder starts it.
static UPKEEP_RUNS: AtomicU64 = AtomicU64::new(0);

const REQUESTS_TOTAL: &str = "http_requests_total";
const REQUEST_DURATION: &str = "http_request_duration_seconds";
const UNMATCHED_ROUTE: &str = "unmatched";
const DURATION_BUCKETS: [f64; 11] = [
    0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 10.0,
];
const STREAM_DURATION: &str = "http_stream_duration_seconds";
const STREAM_DURATION_BUCKETS: [f64; 11] = [
    0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 5.0, 10.0, 30.0, 60.0, 300.0,
];
const UPKEEP_INTERVAL: Duration = if cfg!(test) {
    Duration::from_millis(10)
} else {
    Duration::from_secs(5)
};
const GAUGE_REFRESH_INTERVAL_MS: u64 = 1_000;
const RATE_LIMITED_TOTAL: &str = "pjs_rate_limited_total";
const BYTES_SENT_TOTAL: &str = "pjs_bytes_sent_total";
#[cfg(feature = "websocket-server")]
const WEBSOCKET_CONNECTIONS: &str = "pjs_websocket_connections";
const ACTIVE_SESSIONS: &str = "pjs_active_sessions";
const ACTIVE_STREAMS: &str = "pjs_active_streams";

/// Closed set of `transport` label values for the rate-limit and byte counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Http,
    #[cfg(feature = "websocket-server")]
    WebSocket,
}

/// A counter handle resolved once and reused for every later increment.
///
/// The handle is cached only after this crate's recorder is installed: a set
/// global recorder is never replaced, so the cached handle cannot be a no-op
/// bound to a recorder that is installed later. The handle is resolved through
/// [`metrics::with_recorder`], so a first increment that runs inside
/// `metrics::with_local_recorder` or `set_default_local_recorder` would bind the
/// cached handle to that local recorder for the whole process; pjs never
/// installs local recorders. While the recorder is not installed (including when
/// an embedder owns the global recorder), every increment resolves the handle
/// again.
struct CachedCounter {
    cell: OnceLock<Counter>,
    make: fn() -> Counter,
}

impl CachedCounter {
    const fn new(make: fn() -> Counter) -> Self {
        Self {
            cell: OnceLock::new(),
            make,
        }
    }

    fn increment(&self, amount: u64) {
        self.increment_with(amount, &RECORDER);
    }

    fn increment_with(&self, amount: u64, installed: &OnceLock<PrometheusHandle>) {
        if let Some(counter) = self.cell.get() {
            counter.increment(amount);
        } else if installed.get().is_some() {
            self.cell.get_or_init(self.make).increment(amount);
        } else {
            (self.make)().increment(amount);
        }
    }
}

static HTTP_RATE_LIMITED: CachedCounter =
    CachedCounter::new(|| metrics::counter!(RATE_LIMITED_TOTAL, "transport" => "http"));
static HTTP_BYTES_SENT: CachedCounter =
    CachedCounter::new(|| metrics::counter!(BYTES_SENT_TOTAL, "transport" => "http"));
#[cfg(feature = "websocket-server")]
static WEBSOCKET_RATE_LIMITED: CachedCounter =
    CachedCounter::new(|| metrics::counter!(RATE_LIMITED_TOTAL, "transport" => "websocket"));
#[cfg(feature = "websocket-server")]
static WEBSOCKET_BYTES_SENT: CachedCounter =
    CachedCounter::new(|| metrics::counter!(BYTES_SENT_TOTAL, "transport" => "websocket"));

impl Transport {
    fn rate_limited(self) -> &'static CachedCounter {
        match self {
            Self::Http => &HTTP_RATE_LIMITED,
            #[cfg(feature = "websocket-server")]
            Self::WebSocket => &WEBSOCKET_RATE_LIMITED,
        }
    }

    fn bytes_sent(self) -> &'static CachedCounter {
        match self {
            Self::Http => &HTTP_BYTES_SENT,
            #[cfg(feature = "websocket-server")]
            Self::WebSocket => &WEBSOCKET_BYTES_SENT,
        }
    }
}

/// Count one request or message rejected by a rate limiter.
pub(crate) fn record_rate_limited(transport: Transport) {
    transport.rate_limited().increment(1);
}

/// Add `len` bytes to the bytes-sent counter of `transport`.
pub(crate) fn record_bytes_sent(transport: Transport, len: usize) {
    let len = u64::try_from(len).unwrap_or(u64::MAX);
    transport.bytes_sent().increment(len);
}

/// Histogram counterpart of [`CachedCounter`], with the same caching rules.
struct CachedHistogram {
    cell: OnceLock<Histogram>,
    make: fn() -> Histogram,
}

impl CachedHistogram {
    const fn new(make: fn() -> Histogram) -> Self {
        Self {
            cell: OnceLock::new(),
            make,
        }
    }

    fn record(&self, value: f64) {
        if let Some(histogram) = self.cell.get() {
            histogram.record(value);
        } else if RECORDER.get().is_some() {
            self.cell.get_or_init(self.make).record(value);
        } else {
            (self.make)().record(value);
        }
    }
}

/// Closed set of `format` label values of `http_stream_duration_seconds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamFormatLabel {
    Ndjson,
    Sse,
    Binary,
}

static NDJSON_DURATION: CachedHistogram =
    CachedHistogram::new(|| stream_duration_histogram(StreamFormatLabel::Ndjson));
static SSE_DURATION: CachedHistogram =
    CachedHistogram::new(|| stream_duration_histogram(StreamFormatLabel::Sse));
static BINARY_DURATION: CachedHistogram =
    CachedHistogram::new(|| stream_duration_histogram(StreamFormatLabel::Binary));

fn stream_duration_histogram(format: StreamFormatLabel) -> Histogram {
    metrics::histogram!(STREAM_DURATION, "format" => format.as_str())
}

impl StreamFormatLabel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ndjson => "ndjson",
            Self::Sse => "sse",
            Self::Binary => "binary",
        }
    }

    fn duration(self) -> &'static CachedHistogram {
        match self {
            Self::Ndjson => &NDJSON_DURATION,
            Self::Sse => &SSE_DURATION,
            Self::Binary => &BINARY_DURATION,
        }
    }
}

impl From<StreamFormat> for StreamFormatLabel {
    fn from(format: StreamFormat) -> Self {
        match format {
            StreamFormat::Json | StreamFormat::NdJson => Self::Ndjson,
            StreamFormat::ServerSentEvents => Self::Sse,
            StreamFormat::Binary => Self::Binary,
        }
    }
}

/// Drop guard recording the lifetime of a streamed response body in
/// `http_stream_duration_seconds{format}`.
///
/// The clock starts at the first poll of the body ([`Self::begin`]), so handler
/// and middleware time before the body is not counted. It records exactly once,
/// when dropped: at the end of the body, when the client disconnects mid-body,
/// and, as a zero-length sample, when the body is dropped without being polled.
/// Only [`BatchFrameStream`](crate::infrastructure::http::streaming::BatchFrameStream)
/// (the `frames/stream` route) carries this guard.
#[derive(Debug)]
pub(crate) struct StreamDurationTimer {
    started: Option<Instant>,
    format: StreamFormatLabel,
}

impl StreamDurationTimer {
    pub(crate) fn new(format: StreamFormat) -> Self {
        Self {
            started: None,
            format: format.into(),
        }
    }

    /// Starts the clock; later calls keep the first start.
    pub(crate) fn begin(&mut self) {
        self.started.get_or_insert_with(Instant::now);
    }
}

impl Drop for StreamDurationTimer {
    fn drop(&mut self) {
        let elapsed = self
            .started
            .map_or(0.0, |started| started.elapsed().as_secs_f64());
        self.format.duration().record(elapsed);
    }
}

/// Keeps `pjs_websocket_connections` equal to the number of live guards:
/// incremented on creation, decremented on drop.
#[cfg(feature = "websocket-server")]
#[derive(Debug)]
pub(crate) struct WebSocketConnectionGauge;

#[cfg(feature = "websocket-server")]
impl WebSocketConnectionGauge {
    pub(crate) fn open() -> Self {
        metrics::gauge!(WEBSOCKET_CONNECTIONS).increment(1.0);
        Self
    }
}

#[cfg(feature = "websocket-server")]
impl Drop for WebSocketConnectionGauge {
    fn drop(&mut self) {
        metrics::gauge!(WEBSOCKET_CONNECTIONS).decrement(1.0);
    }
}

/// Lets at most one scrape per second refresh the session and stream gauges,
/// so the unauthenticated `/metrics` cannot amplify session scans. One
/// instance lives in each [`PjsAppState`] and is shared by its clones.
#[derive(Debug)]
pub(crate) struct GaugeRefreshThrottle {
    epoch: Instant,
    /// Milliseconds since `epoch` of the last refresh plus one; 0 = never.
    last_refresh: AtomicU64,
}

impl GaugeRefreshThrottle {
    pub(crate) fn new() -> Self {
        Self {
            epoch: Instant::now(),
            last_refresh: AtomicU64::new(0),
        }
    }

    /// Returns `true` when the caller may refresh now; a caller that loses a
    /// race with a concurrent refresh gets `false`.
    fn try_acquire(&self) -> bool {
        let elapsed_ms = u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX - 1);
        self.try_acquire_at(elapsed_ms)
    }

    /// [`Self::try_acquire`] at `elapsed_ms` milliseconds after `epoch`.
    fn try_acquire_at(&self, elapsed_ms: u64) -> bool {
        let now = elapsed_ms.saturating_add(1);
        let last = self.last_refresh.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < GAUGE_REFRESH_INTERVAL_MS {
            return false;
        }
        self.last_refresh
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    /// Gives the slot back after a failed refresh so the next scrape retries.
    fn release(&self) {
        self.last_refresh.store(0, Ordering::Relaxed);
    }
}

/// Closed set of `method` label values, so an unknown extension method cannot
/// inflate label cardinality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
enum MethodLabel {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Other,
}

impl MethodLabel {
    /// Number of variants; `Other` must stay last.
    const COUNT: usize = Self::Other as usize + 1;

    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
            Self::Other => "other",
        }
    }
}

impl From<&Method> for MethodLabel {
    fn from(method: &Method) -> Self {
        match *method {
            Method::GET => Self::Get,
            Method::HEAD => Self::Head,
            Method::POST => Self::Post,
            Method::PUT => Self::Put,
            Method::PATCH => Self::Patch,
            Method::DELETE => Self::Delete,
            Method::OPTIONS => Self::Options,
            _ => Self::Other,
        }
    }
}

/// Install the global Prometheus recorder, or return the handle from a prior
/// successful install.
///
/// The recorder exports `http_request_duration_seconds` and
/// `http_stream_duration_seconds` as true histograms with explicit buckets.
/// The exporter buffers every histogram sample until upkeep drains it, so a
/// successful install also starts one dedicated `pjs-metrics-upkeep` thread
/// that runs the recorder's upkeep every few seconds. The thread needs no Tokio
/// runtime, so a router built in a synchronous `main`, or whose runtime is
/// later dropped, keeps draining even if `/metrics` is never scraped.
/// [`metrics_handler`] additionally runs upkeep before rendering.
///
/// Every pjs router builder calls this while building, so building a router
/// with the `metrics` feature claims the process-global recorder: an embedder
/// that wants its own recorder must install it before building the router.
///
/// This function is idempotent on success: the first successful call wins, and
/// every subsequent call returns a clone of that same handle and starts no
/// further thread.
///
/// On failure, **nothing is cached**: the next call retries the install. A
/// transient failure (e.g. a competing recorder installed by another library
/// that is later removed) does not permanently disable the `/metrics`
/// endpoint. Concurrent first callers are serialised, so exactly one performs
/// the install.
///
/// # Errors
///
/// Returns [`PjsError::HttpError`] if `PrometheusBuilder::install_recorder()`
/// fails. The underlying error's `Display` text is logged server-side only,
/// once per process; callers that surface this error in an HTTP response
/// (e.g. [`metrics_handler`]) must not leak internal details to the client.
/// The once-per-process guard matters because `metrics_handler` calls this on
/// every unauthenticated, unrate-limited request to `/metrics`, and a
/// sustained failure would otherwise log at ERROR each time.
pub fn install_global_recorder() -> Result<PrometheusHandle, PjsError> {
    install_once(&RECORDER, &INSTALL, || {
        let handle = PrometheusBuilder::new()
            .set_buckets_for_metric(
                Matcher::Full(REQUEST_DURATION.to_owned()),
                &DURATION_BUCKETS,
            )
            .and_then(|builder| {
                builder.set_buckets_for_metric(
                    Matcher::Full(STREAM_DURATION.to_owned()),
                    &STREAM_DURATION_BUCKETS,
                )
            })
            .and_then(PrometheusBuilder::install_recorder)
            .map_err(|e| {
                log_recorder_build_failure_once(&e);
                PjsError::HttpError("failed to install metrics recorder".to_string())
            })?;
        metrics::describe_histogram!(
            STREAM_DURATION,
            metrics::Unit::Seconds,
            "Lifetime of a frames/stream response body, from the first poll to its end or drop"
        );
        if let Err(error) = spawn_upkeep_thread(handle.clone(), UPKEEP_INTERVAL, &UPKEEP_RUNS) {
            tracing::error!(%error, "failed to start metrics upkeep thread; histograms drain only on scrape");
        }
        Ok(handle)
    })
}

/// Runs `install` until it succeeds once: the first success fills `cell`, a
/// failure leaves it empty so the next call retries, and concurrent first
/// callers are serialised by `lock`.
fn install_once<E>(
    cell: &OnceLock<PrometheusHandle>,
    lock: &Mutex<()>,
    install: impl FnOnce() -> Result<PrometheusHandle, E>,
) -> Result<PrometheusHandle, E> {
    if let Some(handle) = cell.get() {
        return Ok(handle.clone());
    }
    let _install = lock.lock();
    if let Some(handle) = cell.get() {
        return Ok(handle.clone());
    }
    let handle = install()?;
    Ok(cell.get_or_init(|| handle).clone())
}

/// Starts a named thread that runs `handle`'s upkeep, then bumps
/// `runs`, then sleeps `interval`, with no dependency on any Tokio runtime. The
/// first pass therefore runs immediately.
pub(crate) fn spawn_upkeep_thread(
    handle: PrometheusHandle,
    interval: Duration,
    runs: &'static AtomicU64,
) -> io::Result<()> {
    std::thread::Builder::new()
        .name("pjs-metrics-upkeep".to_owned())
        .spawn(move || {
            loop {
                handle.run_upkeep();
                runs.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(interval);
            }
        })
        .map(drop)
}

/// Completed upkeep passes across all upkeep threads of this process.
#[cfg(test)]
pub(crate) fn upkeep_runs() -> u64 {
    UPKEEP_RUNS.load(Ordering::Relaxed)
}

/// Install the recorder while a router is being built, so requests served
/// before the first scrape are already counted.
///
/// A failure is logged once by [`install_global_recorder`] and otherwise
/// ignored: [`metrics_handler`] keeps retrying on every scrape.
pub(crate) fn install_for_router() {
    if let Err(error) = install_global_recorder() {
        tracing::debug!(%error, "metrics recorder unavailable while building router");
    }
}

/// Per-route-template metric handles of the request series.
struct RouteSeries {
    route: SharedString,
    histograms: [OnceLock<Histogram>; MethodLabel::COUNT],
    counters: RwLock<HashMap<(MethodLabel, u16), Counter>>,
}

impl RouteSeries {
    fn new(route: &str) -> Self {
        Self {
            route: SharedString::from(Arc::<str>::from(route)),
            histograms: std::array::from_fn(|_| OnceLock::new()),
            counters: RwLock::new(HashMap::new()),
        }
    }

    fn record(&self, method: MethodLabel, status: u16, elapsed: f64) {
        let histogram = self.histograms[method as usize]
            .get_or_init(|| request_histogram(method, self.route.clone()));
        histogram.record(elapsed);
        if let Some(counter) = self.counters.read().get(&(method, status)) {
            counter.increment(1);
            return;
        }
        self.counters
            .write()
            .entry((method, status))
            .or_insert_with(|| request_counter(method, self.route.clone(), status))
            .increment(1);
    }
}

/// Request series handles keyed by route template; bounded by the route table.
#[derive(Default)]
struct RouteCache {
    routes: DashMap<Box<str>, RouteSeries>,
}

impl RouteCache {
    fn record(&self, route: &str, method: MethodLabel, status: u16, elapsed: f64) {
        if let Some(series) = self.routes.get(route) {
            series.record(method, status, elapsed);
            return;
        }
        self.routes
            .entry(Box::from(route))
            .or_insert_with(|| RouteSeries::new(route))
            .record(method, status, elapsed);
    }
}

static ROUTE_CACHE: LazyLock<RouteCache> = LazyLock::new(RouteCache::default);

fn request_counter(method: MethodLabel, route: SharedString, status: u16) -> Counter {
    metrics::counter!(
        REQUESTS_TOTAL,
        "method" => method.as_str(),
        "route" => route,
        "status" => status.to_string(),
    )
}

fn request_histogram(method: MethodLabel, route: SharedString) -> Histogram {
    metrics::histogram!(REQUEST_DURATION, "method" => method.as_str(), "route" => route)
}

fn record_request_uncached(route: &str, method: MethodLabel, status: u16, elapsed: f64) {
    let route = SharedString::from(Arc::<str>::from(route));
    request_counter(method, route.clone(), status).increment(1);
    request_histogram(method, route).record(elapsed);
}

/// Middleware recording `http_requests_total{method,route,status}` and
/// `http_request_duration_seconds{method,route}` for every request.
///
/// `route` is the matched route template (or `unmatched`), never the raw URI,
/// and `method` is limited to the [`MethodLabel`] set, so label cardinality is
/// bounded by the route table. The duration is the time until the response
/// head is produced; the lifetime of a streamed body is recorded separately in
/// `http_stream_duration_seconds{format}`.
///
/// Once the recorder is installed, metric handles are cached per route
/// template, method and status, so the steady path allocates nothing in pjs
/// code (the exporter's histogram storage still allocates a block every few
/// samples). The first request of each series allocates. When an embedder owns
/// the global recorder, every request resolves its handles again. Cached
/// handles assume the exporter has no idle timeout (none is configured) and are
/// resolved through [`metrics::with_recorder`]: a first record made inside
/// `metrics::with_local_recorder` binds the cached handle to that local
/// recorder for the whole process. pjs never installs local recorders.
pub(crate) async fn request_metrics_middleware(request: Request, next: Next) -> Response {
    let method = MethodLabel::from(request.method());
    let matched = request.extensions().get::<MatchedPath>().cloned();
    let started = Instant::now();

    let response = next.run(request).await;

    let elapsed = started.elapsed().as_secs_f64();
    let route = matched
        .as_ref()
        .map_or(UNMATCHED_ROUTE, MatchedPath::as_str);
    let status = response.status().as_u16();
    if RECORDER.get().is_some() {
        ROUTE_CACHE.record(route, method, status, elapsed);
    } else {
        record_request_uncached(route, method, status, elapsed);
    }
    response
}

/// Log once (per process) the raw error from `PrometheusBuilder::install_recorder()`,
/// so a sustained failure doesn't flood logs at ERROR on every retry — see
/// [`install_global_recorder`]'s `# Errors` section for why the guard is needed.
fn log_recorder_build_failure_once(e: &impl std::fmt::Display) {
    static WARNED: std::sync::Once = std::sync::Once::new();
    WARNED.call_once(|| {
        tracing::error!(error = %e, "failed to install Prometheus recorder (logged once)");
    });
}

/// Axum handler that renders current Prometheus metrics.
///
/// The recorder is normally installed when the router is built; the handler
/// installs it if that failed earlier, refreshes the `pjs_active_sessions` and
/// `pjs_active_streams` gauges from the system-stats query (at most once per
/// second per [`PjsAppState`]), runs upkeep, and renders. It takes the
/// application state so it mounts on any `Router<PjsAppState<R, P, F>>`.
///
/// `/metrics` is unauthenticated, so on installation failure the response
/// body must never expose the underlying error's `Display` text — the
/// error is logged server-side only and the client gets a generic message.
pub async fn metrics_handler<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
) -> impl axum::response::IntoResponse
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    match install_global_recorder() {
        Ok(handle) => {
            if state.metrics_throttle.try_acquire() && !refresh_state_gauges(&state).await {
                state.metrics_throttle.release();
            }
            handle.run_upkeep();
            let body = handle.render();
            let mut response = Response::new(axum::body::Body::from(body));
            response.headers_mut().insert(
                axum::http::header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
            );
            response
        }
        Err(_) => {
            let mut response =
                Response::new(axum::body::Body::from("metrics recorder unavailable"));
            *response.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
            response
        }
    }
}

/// Returns whether the gauges were refreshed.
async fn refresh_state_gauges<R, P, F>(state: &PjsAppState<R, P, F>) -> bool
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    match query_system_stats(state, StatsScope::All).await {
        Ok(stats) => {
            if stats.scan_limit_reached {
                tracing::warn!("state gauges are lower bounds: session scan limit reached");
            }
            metrics::gauge!(ACTIVE_SESSIONS).set(stats.active_sessions as f64);
            metrics::gauge!(ACTIVE_STREAMS).set(stats.active_streams as f64);
            true
        }
        Err(error) => {
            tracing::warn!(%error, "failed to refresh state gauges");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_idempotent() {
        let h1 = install_global_recorder().expect("first install");
        let h2 = install_global_recorder().expect("second install");
        // The recorder is global and other tests record concurrently, so compare
        // a uniquely named counter instead of the whole output.
        metrics::counter!("pjs_test_install_idempotent_total").increment(1);
        let line = "pjs_test_install_idempotent_total 1";
        assert!(h1.render().contains(line));
        assert!(h2.render().contains(line));
    }

    fn wait_for_runs_above(runs: &AtomicU64, before: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while runs.load(Ordering::Relaxed) <= before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        runs.load(Ordering::Relaxed) > before
    }

    #[test]
    fn upkeep_thread_runs_without_runtime_or_render() {
        static LOCAL_RUNS: AtomicU64 = AtomicU64::new(0);
        let handle = PrometheusBuilder::new().build_recorder().handle();
        spawn_upkeep_thread(handle, Duration::from_millis(10), &LOCAL_RUNS).expect("spawn");
        assert!(wait_for_runs_above(&LOCAL_RUNS, 1));
    }

    /// Only the thread started by the first install bumps the global counter,
    /// so growth proves the install path spawned it, whichever test installed first.
    #[test]
    fn router_install_outside_runtime_starts_upkeep() {
        assert!(tokio::runtime::Handle::try_current().is_err());
        let before = upkeep_runs();
        install_for_router();
        assert!(wait_for_runs_above(&UPKEEP_RUNS, before));
    }

    #[test]
    fn throttle_admits_one_refresh_per_interval() {
        let throttle = GaugeRefreshThrottle::new();
        assert!(throttle.try_acquire());
        assert!(!throttle.try_acquire());
    }

    #[test]
    fn throttle_admits_again_exactly_at_the_interval() {
        let throttle = GaugeRefreshThrottle::new();
        assert!(throttle.try_acquire_at(0));
        assert!(!throttle.try_acquire_at(GAUGE_REFRESH_INTERVAL_MS - 1));
        assert!(throttle.try_acquire_at(GAUGE_REFRESH_INTERVAL_MS));
    }

    #[test]
    fn concurrent_acquirers_admit_exactly_one() {
        let throttle = GaugeRefreshThrottle::new();
        let barrier = std::sync::Barrier::new(8);
        let admitted = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        throttle.try_acquire_at(0)
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("worker joins"))
                .filter(|admitted| *admitted)
                .count()
        });
        assert_eq!(admitted, 1);
    }

    #[test]
    fn released_slot_is_available_again() {
        let throttle = GaugeRefreshThrottle::new();
        assert!(throttle.try_acquire());
        throttle.release();
        assert!(throttle.try_acquire());
    }

    fn local_handle() -> PrometheusHandle {
        PrometheusBuilder::new().build_recorder().handle()
    }

    #[test]
    fn failed_install_leaves_the_cell_empty_and_is_retried() {
        let cell = OnceLock::new();
        let lock = Mutex::new(());
        let calls = AtomicU64::new(0);
        let attempt = |succeed: bool| {
            install_once(&cell, &lock, || {
                calls.fetch_add(1, Ordering::Relaxed);
                if succeed {
                    Ok(local_handle())
                } else {
                    Err("busy")
                }
            })
        };

        assert!(attempt(false).is_err());
        assert!(cell.get().is_none());
        assert!(attempt(false).is_err());
        assert!(attempt(true).is_ok());
        assert!(cell.get().is_some());
        assert!(attempt(false).is_ok());
        assert_eq!(calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn concurrent_first_installs_run_the_closure_once() {
        let cell = OnceLock::new();
        let lock = Mutex::new(());
        let calls = AtomicU64::new(0);
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    install_once(&cell, &lock, || {
                        calls.fetch_add(1, Ordering::Relaxed);
                        Ok::<_, ()>(local_handle())
                    })
                    .expect("install succeeds");
                });
            }
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn cached_counter_fills_only_once_the_recorder_is_installed() {
        static COUNTER: CachedCounter =
            CachedCounter::new(|| metrics::counter!("pjs_test_cached_counter_total"));
        let not_installed = OnceLock::new();
        COUNTER.increment_with(1, &not_installed);
        assert!(COUNTER.cell.get().is_none());

        let installed = OnceLock::from(local_handle());
        COUNTER.increment_with(1, &installed);
        assert!(COUNTER.cell.get().is_some());
    }

    #[test]
    fn cached_and_uncached_request_paths_render_the_same_series() {
        let render = |record: &dyn Fn()| {
            let recorder = PrometheusBuilder::new().build_recorder();
            let handle = recorder.handle();
            metrics::with_local_recorder(&recorder, record);
            let rendered = handle.render();
            let mut lines: Vec<String> = rendered.lines().map(str::to_owned).collect();
            lines.sort_unstable();
            lines
        };

        let cached = render(&|| RouteCache::default().record("/same", MethodLabel::Put, 201, 0.5));
        let uncached = render(&|| record_request_uncached("/same", MethodLabel::Put, 201, 0.5));

        assert!(!cached.is_empty());
        assert_eq!(cached, uncached);
    }

    #[test]
    fn route_cache_reuses_handles_and_reaches_the_recorder() {
        let cache = RouteCache::default();
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            cache.record("/cached", MethodLabel::Get, 200, 0.01);
            cache.record("/cached", MethodLabel::Get, 200, 0.02);
            cache.record("/cached", MethodLabel::Post, 404, 0.03);
        });

        assert_eq!(cache.routes.len(), 1);
        let series = cache.routes.get("/cached").expect("route cached");
        assert_eq!(series.counters.read().len(), 2);
        let body = handle.render();
        let get_line = body
            .lines()
            .find(|line| line.starts_with("http_requests_total") && line.contains("\"GET\""))
            .expect("GET series rendered");
        assert!(get_line.ends_with(" 2"), "{body}");
    }

    #[test]
    fn unknown_methods_map_to_other() {
        let custom = Method::from_bytes(b"XCUSTOM").expect("valid token");
        assert_eq!(MethodLabel::from(&custom).as_str(), "other");
        assert_eq!(MethodLabel::from(&Method::PATCH).as_str(), "PATCH");
    }
}
