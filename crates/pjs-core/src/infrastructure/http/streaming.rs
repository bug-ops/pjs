//! Advanced streaming implementations for different protocols

use crate::application::offload;
use crate::domain::entities::Frame;
use crate::infrastructure::http::response_budget::EncodedBody;
use async_stream::{stream, try_stream};
use axum::{
    body::Body,
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use futures::{Stream, StreamExt};
use headers_accept::Accept;
use mediatype::{MediaType, MediaTypeBuf, Name, names};
use sonic_rs::writer::WriteExt;
use std::convert::Infallible;
use std::str::FromStr;
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;

/// Streaming format types
#[derive(Debug, Clone, Copy)]
pub enum StreamFormat {
    /// Standard JSON array streaming
    Json,
    /// Newline-delimited JSON
    NdJson,
    /// Server-Sent Events
    ServerSentEvents,
    /// Binary PJS protocol
    Binary,
}

/// Maximum number of comma-separated `Accept` entries considered during content
/// negotiation.
///
/// Bounds iteration over untrusted input (project security invariant); entries
/// beyond this count are ignored, not rejected. Enforced by truncating the raw
/// header string *before* it reaches [`headers_accept`]'s parser, since that
/// crate does not itself bound entry count.
const MAX_ACCEPT_ENTRIES: usize = 16;

/// Non-standard "ndjson" subtype name.
///
/// Not present in [`mediatype`]'s built-in IANA registry constants (`x-`
/// prefixed extension types aren't registered), so it is declared here.
const X_NDJSON: Name<'static> = Name::new_unchecked("x-ndjson");

/// Server-supported media ranges for this route, paired with the
/// [`StreamFormat`] each selects.
///
/// Order is the tie-break preference used when [`Accept::negotiate`] finds
/// multiple candidates matching the same `Accept` entry at equal specificity
/// and `q` (e.g. a bare `*/*`, which matches every entry
/// here equally) — [`StreamFormat::Json`] listed first preserves the
/// permissive default fallback.
static SUPPORTED_MEDIA_TYPES: [(MediaType<'static>, StreamFormat); 4] = [
    (
        MediaType::new(names::APPLICATION, names::JSON),
        StreamFormat::Json,
    ),
    (
        MediaType::new(names::TEXT, names::EVENT_STREAM),
        StreamFormat::ServerSentEvents,
    ),
    (
        MediaType::new(names::APPLICATION, X_NDJSON),
        StreamFormat::NdJson,
    ),
    (
        MediaType::new(names::APPLICATION, names::OCTET_STREAM),
        StreamFormat::Binary,
    ),
];

/// Whether `media_range` is eligible for negotiation.
///
/// Wildcards are restricted to exactly `*/*` and `application/*`
/// (case-insensitive) — the only two forms this route has ever supported.
/// Any other range containing a `*` (e.g. `text/*`, `*/x-ndjson`) is rejected
/// here rather than handed to `headers_accept`, whose wildcard matching is
/// general RFC 9110 `type/*`/`*/*` matching — broader than this route's
/// historical, scoped wildcard support, and would otherwise let e.g.
/// `*/x-ndjson` match every candidate the same as `*/*`. Non-wildcard ranges
/// are always eligible; an unrecognized concrete type (e.g. `application/xml`)
/// simply never matches any candidate in [`SUPPORTED_MEDIA_TYPES`] and falls
/// through to the permissive fallback.
fn is_supported_media_range(media_range: &str) -> bool {
    !media_range.contains('*')
        || media_range.eq_ignore_ascii_case("*/*")
        || media_range.eq_ignore_ascii_case("application/*")
}

/// Formats an already-clamped `q` (`[0.0, 1.0]`) to the `<=3` fractional digits
/// `headers_accept`'s `QValue` grammar requires.
///
/// Rounds to the nearest representable value, but never rounds a positive `q`
/// down to `0.000` — `headers_accept` treats `q=0` as an explicit rejection of
/// the entry, so floor-rounding e.g. `q=0.0004` to `0.000` would flip a
/// (barely) acceptable preference into a hard rejection.
fn format_q(q: f32) -> String {
    if q <= 0.0 {
        return "0.000".to_string();
    }
    let milli = ((q * 1000.0).round() as u32).max(1);
    if milli >= 1000 {
        "1.000".to_string()
    } else {
        format!("0.{milli:03}")
    }
}

impl StreamFormat {
    /// Picks a streaming format for the request's `Accept` header.
    ///
    /// Negotiation is RFC 9110 §12.5.1-conformant for this route's supported media
    /// ranges, delegated to [`headers_accept::Accept::negotiate`]: candidates are
    /// ranked by `q` value first and by media-range specificity as the tiebreaker
    /// (exact match > `application/*` > `*/*`).
    ///
    /// - `q=0` is an explicit rejection of that media range and drops the entry.
    /// - A `q` parameter that is non-finite (`nan`/`inf`/`-inf`) or otherwise fails
    ///   to parse as a float drops its entry — a malformed preference is treated
    ///   as "no preference stated", not "highest preference". This is validated
    ///   before delegating to `headers_accept`, whose own default treats an
    ///   unparsable `q` as absent (i.e. `1.0`, the highest priority) rather than
    ///   dropping the entry.
    /// - A finite but out-of-range `q` (e.g. `q=5`) is clamped to `[0.0, 1.0]` and
    ///   the entry is kept — matching the pre-migration hand-rolled parser's
    ///   `.clamp(0.0, 1.0)` exactly (not dropped; only `q=0`, non-finite, and
    ///   unparsable `q` are dropped).
    /// - Wildcard matching is restricted to exactly `*/*` and `application/*`
    ///   (case-insensitive). `*/*` matches all four candidates
    ///   (`application/json`, `text/event-stream`, `application/x-ndjson`,
    ///   `application/octet-stream`); `application/*` matches only the three
    ///   `application/` ones, never `text/event-stream`. Each candidate is
    ///   first locked onto its own most specific matching entry, so a
    ///   concrete entry for it (e.g. `application/json;q=0`) takes precedence
    ///   over the wildcard for that candidate only. Ties resolve in
    ///   candidate order (JSON, SSE, NDJSON, binary): a bare wildcard yields
    ///   [`Self::Json`], `application/json;q=0, */*` yields
    ///   [`Self::ServerSentEvents`], and `application/json;q=0, application/*`
    ///   yields [`Self::NdJson`].
    ///   Any other range containing a `*` (e.g. `text/*`, `*/x-ndjson`) is
    ///   rejected rather than delegated to `headers_accept`'s more general
    ///   `type/*`/`*/*` matching, which is broader than this route's
    ///   historical, scoped wildcard support.
    /// - Each surviving entry is validated as a well-formed media type
    ///   independently, before negotiation; a malformed entry (e.g. `garbage!!`)
    ///   is dropped individually and does not discard the rest of the header —
    ///   `headers_accept::Accept::from_str` itself fails the *entire* header on a
    ///   single bad entry, so this crate is never handed anything but
    ///   already-validated, surviving entries.
    /// - At most `MAX_ACCEPT_ENTRIES` (16) comma-separated entries are considered;
    ///   any beyond that bound are silently ignored. This bound is enforced by
    ///   truncating the raw header string before it reaches `headers_accept`'s
    ///   parser, since that crate does not itself bound entry count.
    /// - A missing header, an unparsable header value, or no entry surviving
    ///   negotiation all fall back to [`Self::Json`].
    pub fn from_accept_header(headers: &HeaderMap) -> Self {
        let Some(accept) = headers.get(header::ACCEPT) else {
            return Self::Json;
        };
        let Ok(accept_str) = accept.to_str() else {
            return Self::Json;
        };

        let mut sanitized_entries: Vec<String> = Vec::new();
        for entry in accept_str.split(',').take(MAX_ACCEPT_ENTRIES) {
            let mut parts = entry.split(';');
            let media_range = parts.next().unwrap_or("").trim();
            if media_range.is_empty() || !is_supported_media_range(media_range) {
                continue;
            }

            let mut q_str: Option<&str> = None;
            for param in parts {
                let mut kv = param.splitn(2, '=');
                let name = kv.next().unwrap_or("").trim();
                if name.eq_ignore_ascii_case("q") {
                    q_str = Some(kv.next().unwrap_or("").trim());
                    break;
                }
            }

            let sanitized = match q_str {
                None => media_range.to_string(),
                Some(raw_q) => {
                    let Ok(q) = raw_q.parse::<f32>() else {
                        continue;
                    };
                    if !q.is_finite() {
                        continue;
                    }
                    format!("{media_range};q={}", format_q(q.clamp(0.0, 1.0)))
                }
            };

            // Validate independently, per entry: `Accept::from_str` fails the
            // whole header on a single malformed entry (S1), so a bad entry must
            // be dropped here, before the survivors are ever joined together.
            if MediaTypeBuf::from_str(&sanitized).is_err() {
                continue;
            }
            sanitized_entries.push(sanitized);
        }

        if sanitized_entries.is_empty() {
            return Self::Json;
        }
        let Ok(accept) = Accept::from_str(&sanitized_entries.join(",")) else {
            return Self::Json;
        };

        let Some(best) = accept.negotiate(SUPPORTED_MEDIA_TYPES.iter().map(|(mt, _)| mt)) else {
            return Self::Json;
        };
        SUPPORTED_MEDIA_TYPES
            .iter()
            .find(|(mt, _)| mt == best)
            .map_or(Self::Json, |(_, format)| *format)
    }

    /// MIME type that corresponds to this streaming format.
    pub fn content_type(&self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::NdJson => "application/x-ndjson",
            Self::ServerSentEvents => "text/event-stream",
            Self::Binary => "application/octet-stream",
        }
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Writes `frames` to `out` as `format` sends them, flushing after each frame,
/// which makes it a chunk of its own in a response body.
///
/// Newline-delimited formats hold one JSON object per frame and line (#167):
/// `StreamFormat::Json` and `StreamFormat::NdJson` produce identical wire bytes,
/// only `content_type()` differs.
pub(crate) fn write_frames<W: WriteExt>(
    frames: &[Frame],
    format: StreamFormat,
    out: &mut W,
) -> Result<(), StreamTransportError> {
    let (prefix, suffix): (&[u8], &[u8]) = match format {
        StreamFormat::Json | StreamFormat::NdJson => (b"", b"\n"),
        StreamFormat::ServerSentEvents => (b"data: ", b"\n\n"),
        StreamFormat::Binary => return Ok(sonic_rs::to_writer(out, frames)?),
    };
    let io = |error: std::io::Error| StreamTransportError::Io(error.to_string());
    for frame in frames {
        out.write_all(prefix).map_err(io)?;
        sonic_rs::to_writer(&mut *out, frame)?;
        out.write_all(suffix).map_err(io)?;
        out.flush().map_err(io)?;
    }
    Ok(())
}

fn format_batch_owned(
    frames: &[Frame],
    format: StreamFormat,
) -> Result<Vec<u8>, StreamTransportError> {
    let mut out = Vec::new();
    write_frames(frames, format, &mut out)?;
    Ok(out)
}

/// Bounds the offloaded encoding of all streams built by
/// [`BatchFrameStream::into_stream`].
static ENCODE_PERMITS: LazyLock<Arc<Semaphore>> = LazyLock::new(offload::default_permits);

// ---------------------------------------------------------------------------
// BatchFrameStream
// ---------------------------------------------------------------------------

#[cfg(feature = "metrics")]
fn record_http_bytes(bytes: &[u8]) {
    use crate::infrastructure::http::metrics::{Transport, record_bytes_sent};
    record_bytes_sent(Transport::Http, bytes.len());
}

#[cfg(not(feature = "metrics"))]
fn record_http_bytes(_bytes: &[u8]) {}

#[cfg(feature = "metrics")]
use crate::infrastructure::http::metrics::StreamDurationTimer;

/// No-op stand-in for the metrics drop guard when `metrics` is off.
#[cfg(not(feature = "metrics"))]
struct StreamDurationTimer;

#[cfg(not(feature = "metrics"))]
impl StreamDurationTimer {
    fn new(_format: StreamFormat) -> Self {
        Self
    }

    fn begin(&mut self) {}
}

/// Batch frame stream for improved throughput.
pub struct BatchFrameStream<S> {
    inner: S,
    format: StreamFormat,
    batch_size: usize,
}

impl<S> BatchFrameStream<S>
where
    S: Stream<Item = Frame> + Unpin + Send + 'static,
{
    /// Wrap a frame stream and emit batches of up to `batch_size` frames.
    pub fn new(stream: S, format: StreamFormat, batch_size: usize) -> Self {
        Self {
            inner: stream,
            format,
            batch_size,
        }
    }

    /// Returns the `Content-Type` that accurately describes what this stream emits.
    ///
    /// `BatchFrameStream` serializes each batch as newline-delimited JSON objects,
    /// so `StreamFormat::Json` is promoted to `application/x-ndjson` — the output
    /// is not a single well-formed JSON document and must not be advertised as one.
    pub fn content_type(&self) -> &'static str {
        match self.format {
            StreamFormat::Json => "application/x-ndjson",
            other => other.content_type(),
        }
    }

    /// Consume the builder and return a `Stream` of formatted batch payloads.
    ///
    /// Each item is one full batch as `Vec<u8>`. For `StreamFormat::Json` and
    /// `StreamFormat::NdJson` the bytes hold one JSON object per frame, one
    /// per line (NDJSON-of-objects, #167). The stream item type is binary
    /// (`Vec<u8>`, not `String`) to leave room for future per-batch
    /// compression (#226).
    ///
    /// Inside a Tokio runtime a large batch is encoded on the blocking pool, at
    /// most one per CPU across all such streams, and a run of ready batches
    /// yields to the runtime, so that polling never holds a worker for long.
    ///
    /// With the `metrics` feature, the stream's lifetime from its first poll to
    /// its end or drop is recorded in `http_stream_duration_seconds{format}`,
    /// as is that of the `frames/stream` route; other
    /// `create_streaming_response` callers record nothing.
    pub fn into_stream(
        self,
    ) -> impl Stream<Item = Result<Vec<u8>, StreamTransportError>> + Send + 'static {
        let Self {
            inner,
            format,
            batch_size,
        } = self;
        let duration_timer = StreamDurationTimer::new(format);
        try_stream! {
            let mut duration_timer = duration_timer;
            duration_timer.begin();
            let mut batch: Vec<Frame> = Vec::with_capacity(batch_size);
            let mut bytes_since_yield = 0_usize;
            futures::pin_mut!(inner);
            let encode = move |frames: Vec<Frame>| async move {
                let large = offload::are_frames_large(&frames);
                offload::run_bounded(&ENCODE_PERMITS, large, move || {
                    format_batch_owned(&frames, format)
                })
                .await
            };

            while let Some(frame) = inner.next().await {
                batch.push(frame);
                if batch.len() >= batch_size {
                    let full = std::mem::replace(&mut batch, Vec::with_capacity(batch_size));
                    let bytes = encode(full).await?;
                    record_http_bytes(&bytes);
                    bytes_since_yield = bytes_since_yield.saturating_add(bytes.len());
                    yield bytes;
                    // Many small batches must not add up to one long step of the worker.
                    if bytes_since_yield > offload::INLINE_DOCUMENT_MAX_COST {
                        tokio::task::yield_now().await;
                        bytes_since_yield = 0;
                    }
                }
            }

            if !batch.is_empty() {
                let bytes = encode(batch).await?;
                record_http_bytes(&bytes);
                yield bytes;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Stream error types
// ---------------------------------------------------------------------------

/// Stream error types
#[derive(Debug, thiserror::Error)]
pub enum StreamTransportError {
    /// Frame failed to serialize to JSON.
    #[error("Serialization error: {0}")]
    Serialization(#[from] sonic_rs::Error),

    /// Underlying I/O or transport failure.
    #[error("IO error: {0}")]
    Io(String),

    /// Internal buffer overflowed before consumers could drain it.
    #[error("Buffer overflow")]
    BufferOverflow,

    /// The stream was closed before completing the operation.
    #[error("Stream closed")]
    StreamClosed,
}

// ---------------------------------------------------------------------------
// Response helper
// ---------------------------------------------------------------------------

/// Create a response with appropriate headers for the given streaming format.
///
/// The stream item type is `Vec<u8>` (binary). This is the canonical type for
/// both UTF-8 textual formats (`Json`, `NdJson`, `ServerSentEvents`) and binary
/// payloads (`Binary`, e.g. gzip-compressed output).
pub fn create_streaming_response<S>(
    stream: S,
    format: StreamFormat,
) -> Result<Response, StreamTransportError>
where
    S: Stream<Item = Result<Vec<u8>, StreamTransportError>> + Send + 'static,
{
    format_response(Body::from_stream(stream), format)
}

/// The response of the `frames/stream` route: the segments of a page that is
/// already encoded.
pub(crate) fn frame_page_response(
    page: EncodedBody,
    format: StreamFormat,
) -> Result<Response, StreamTransportError> {
    let mut duration_timer = StreamDurationTimer::new(format);
    let segments = stream! {
        duration_timer.begin();
        for segment in page.into_segments() {
            record_http_bytes(&segment);
            yield Ok::<_, Infallible>(segment);
        }
    };
    // A sequence of objects is not one JSON document.
    let advertised = match format {
        StreamFormat::Json => StreamFormat::NdJson,
        other => other,
    };
    format_response(Body::from_stream(segments), advertised)
}

fn format_response(body: Body, format: StreamFormat) -> Result<Response, StreamTransportError> {
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, format.content_type())
        .header(header::CACHE_CONTROL, "no-cache");

    // No manual `Transfer-Encoding` or `Connection` here: the response body encoder
    // (hyper) owns transfer framing and connection-management headers, and
    // applications must not set either by hand. On HTTP/2 both are illegal and
    // hyper logs a WARN per response when either is present (verified: hyper
    // `proto/h2/mod.rs:50`) — real, current log spam in any HTTP/2 deployment of
    // this route, since SSE (which previously set `Connection: keep-alive`) is a
    // first-class negotiated format here. On HTTP/1.1 a manually-set
    // `Transfer-Encoding` can also collide with body-length-derived framing in
    // other code paths; that hazard is latent here (`Body::from_stream` reports
    // `BodyLength::Unknown`, so nothing on this response path derives a
    // `Content-Length` to collide with) but is not the reason for this rule — the
    // encoder owning framing is. `X-Accel-Buffering` is a reverse-proxy hint, not a
    // connection-management header, and is unaffected by either concern.
    if let StreamFormat::ServerSentEvents = format {
        response = response.header("X-Accel-Buffering", "no");
    }

    response
        .body(body)
        .map_err(|e| StreamTransportError::Io(e.to_string()))
}

/// Create a streaming response with an explicit `Content-Type`.
///
/// Use this when the stream's content-type cannot be derived from [`StreamFormat`]
/// alone — for example, when a [`BatchFrameStream`] promotes `StreamFormat::Json`
/// to `application/x-ndjson` via [`BatchFrameStream::content_type()`].
///
/// # Example
///
/// ```rust,no_run
/// # use pjson_rs::infrastructure::http::streaming::{
/// #     BatchFrameStream, StreamFormat, create_streaming_response_with_content_type,
/// # };
/// # use futures::stream;
/// # use pjson_rs::domain::entities::Frame;
/// # async fn example() -> Result<axum::response::Response, Box<dyn std::error::Error>> {
/// let frames = stream::iter(Vec::<Frame>::new());
/// let batch = BatchFrameStream::new(frames, StreamFormat::Json, 10);
/// let content_type = batch.content_type();
/// let response = create_streaming_response_with_content_type(batch.into_stream(), content_type)?;
/// # Ok(response)
/// # }
/// ```
pub fn create_streaming_response_with_content_type<S>(
    stream: S,
    content_type: &str,
) -> Result<Response, StreamTransportError>
where
    S: Stream<Item = Result<Vec<u8>, StreamTransportError>> + Send + 'static,
{
    let body = axum::body::Body::from_stream(stream);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body)
        .map_err(|e| StreamTransportError::Io(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::Frame;
    use crate::domain::value_objects::{JsonData, StreamId};
    use axum::http::header;
    use core::assert_matches;
    use futures::StreamExt;
    use futures::stream;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    fn make_skeleton_frame() -> Frame {
        Frame::skeleton(StreamId::new(), 1, JsonData::Null)
    }

    // -----------------------------------------------------------------------
    // PendingThenReady: adversarial test stream
    //
    // Returns `Poll::Pending` exactly `pending_per_item` times before each
    // item, then `Poll::Ready(Some(item))`. After exhaustion, always returns
    // `Poll::Ready(None)` (done short-circuit prevents spurious Pending phases
    // after completion, making it compatible with fused-stream consumers).
    // -----------------------------------------------------------------------

    struct PendingThenReady<I: Iterator> {
        iter: I,
        pending_remaining: usize,
        pending_per_item: usize,
        /// Short-circuit: once the inner iterator is exhausted, never return
        /// Pending again so that fused consumers and select!-driven code work.
        done: bool,
    }

    impl<I: Iterator> PendingThenReady<I> {
        fn new(iter: I, pending_per_item: usize) -> Self {
            Self {
                iter,
                pending_remaining: pending_per_item,
                pending_per_item,
                done: false,
            }
        }
    }

    impl<I: Iterator + Unpin> Stream for PendingThenReady<I> {
        type Item = I::Item;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            if self.done {
                return Poll::Ready(None);
            }
            if self.pending_remaining > 0 {
                self.pending_remaining -= 1;
                // CRITICAL: re-arm the waker so the executor will poll again.
                // Without this the stream stalls forever — exactly the pattern
                // that exposes #166 in hand-rolled poll_next impls.
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            match self.iter.next() {
                Some(item) => {
                    self.pending_remaining = self.pending_per_item;
                    Poll::Ready(Some(item))
                }
                None => {
                    self.done = true;
                    Poll::Ready(None)
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Existing tests (updated to use .into_stream())
    // -----------------------------------------------------------------------

    #[test]
    fn test_stream_format_detection() {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT, "text/event-stream".parse().unwrap());

        let format = StreamFormat::from_accept_header(&headers);
        assert_matches!(format, StreamFormat::ServerSentEvents);
    }

    /// Each output line must be a valid JSON object (NDJSON-of-objects, #167).
    #[tokio::test]
    async fn test_batch_frame_stream_multiple_batches() {
        let frames: Vec<Frame> = (0..5).map(|_| make_skeleton_frame()).collect();
        let frame_stream = stream::iter(frames);

        // batch_size=2 → two full batches of 2 and one remainder batch of 1
        let batch_stream = BatchFrameStream::new(frame_stream, StreamFormat::Json, 2);
        let collected: Vec<Result<Vec<u8>, StreamTransportError>> =
            batch_stream.into_stream().collect().await;

        assert_eq!(
            collected.len(),
            3,
            "expected 3 batches for 5 frames with batch_size=2"
        );

        let mut total_objects = 0usize;
        for result in &collected {
            let batch_bytes = result.as_ref().expect("batch should not error");
            let batch_str = std::str::from_utf8(batch_bytes).expect("uncompressed batch is UTF-8");
            for line in batch_str.lines() {
                if line.is_empty() {
                    continue;
                }
                let parsed: serde_json::Value =
                    serde_json::from_str(line).expect("each line must be valid JSON");
                assert!(
                    parsed.is_object(),
                    "each line must be a JSON object (NDJSON-of-objects), got: {line}"
                );
                total_objects += 1;
            }
        }
        assert_eq!(
            total_objects, 5,
            "total parsed objects across all batches must equal 5"
        );
    }

    // -----------------------------------------------------------------------
    // New tests using PendingThenReady (#168)
    // -----------------------------------------------------------------------

    /// `BatchFrameStream` with batch_size=3 over 6 frames must emit exactly 2
    /// batches, even when the inner stream interleaves `Poll::Pending`.
    /// The half-batch-on-Pending heuristic (removed) would have emitted more.
    #[test]
    fn test_batch_stream_emits_only_full_batches_under_pending() {
        tokio_test::block_on(async {
            let frames: Vec<Frame> = (0..6).map(|_| make_skeleton_frame()).collect();
            let inner = PendingThenReady::new(frames.into_iter(), 2);
            let batch = BatchFrameStream::new(inner, StreamFormat::Json, 3);
            let collected: Vec<_> = batch.into_stream().collect().await;
            assert_eq!(
                collected.len(),
                2,
                "6 frames at batch_size=3 must yield exactly 2 batches"
            );
            for r in collected {
                assert!(r.is_ok());
            }
        });
    }

    /// `into_stream` alone takes a large batch off the async worker (#1055):
    /// with the only blocking thread held it cannot finish, a small one can.
    #[test]
    fn test_batch_stream_encodes_a_large_batch_on_the_blocking_pool() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .expect("runtime");

        runtime.block_on(async {
            let body = |len| {
                let data = JsonData::string("x".repeat(len));
                let frame = Frame::skeleton(StreamId::new(), 1, data);
                BatchFrameStream::new(stream::iter([frame]), StreamFormat::NdJson, 1).into_stream()
            };
            let (release, held) = std::sync::mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());

            let mut small = std::pin::pin!(body(100));
            assert!(futures::poll!(small.next()).is_ready());
            let mut large = std::pin::pin!(body(offload::INLINE_DOCUMENT_MAX_COST));
            assert!(futures::poll!(large.next()).is_pending());

            release.send(()).expect("blocker waits");
            blocker.await.expect("blocker ends").expect("released");
            assert_matches!(large.next().await, Some(Ok(_)));
        });
    }

    /// A run of ready frames hands the worker back once per inline budget of
    /// output (#1055), and small runs are not interrupted.
    #[test]
    fn test_batch_stream_yields_between_ready_frames() {
        let pending_polls = |count: usize| {
            let frames = (0..count)
                .map(|_| Frame::skeleton(StreamId::new(), 1, JsonData::string("x".repeat(10_000))));
            let batch = BatchFrameStream::new(stream::iter(frames), StreamFormat::NdJson, 1);
            let mut body = std::pin::pin!(batch.into_stream());
            let mut cx = Context::from_waker(std::task::Waker::noop());
            let (mut pending, mut chunks) = (0, 0);
            loop {
                match body.as_mut().poll_next(&mut cx) {
                    Poll::Ready(Some(chunk)) => chunks += usize::from(chunk.is_ok()),
                    Poll::Ready(None) => break,
                    Poll::Pending => pending += 1,
                }
            }
            assert_eq!(chunks, count);
            pending
        };

        assert_eq!(pending_polls(3), 0);
        assert_eq!(pending_polls(12), 3);
    }

    /// Validates the r3 wire format for all four `StreamFormat` variants of
    /// `BatchFrameStream`:
    /// - `Json` → one JSON object per line per frame (NDJSON-of-objects)
    /// - `NdJson` → identical bytes to `Json`
    /// - `ServerSentEvents` → `data: <object>\n\n` per frame
    /// - `Binary` → single JSON array, no trailing newline
    #[tokio::test]
    async fn test_batch_stream_ndjson_objects_per_line() {
        let make_frames = || -> Vec<Frame> { (0..3).map(|_| make_skeleton_frame()).collect() };

        // Json: one object per line
        let result_json: Vec<_> =
            BatchFrameStream::new(stream::iter(make_frames()), StreamFormat::Json, 10)
                .into_stream()
                .collect()
                .await;
        assert_eq!(result_json.len(), 1);
        let json_bytes = result_json[0].as_ref().unwrap();
        let json_str = std::str::from_utf8(json_bytes).unwrap();
        for line in json_str.lines() {
            if line.is_empty() {
                continue;
            }
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(v.is_object(), "Json format: each line must be an object");
        }

        // NdJson: same wire shape as Json — one object per line per frame.
        let result_ndjson: Vec<_> =
            BatchFrameStream::new(stream::iter(make_frames()), StreamFormat::NdJson, 10)
                .into_stream()
                .collect()
                .await;
        assert_eq!(result_ndjson.len(), 1);
        let ndjson_bytes = result_ndjson[0].as_ref().unwrap();
        let ndjson_str = std::str::from_utf8(ndjson_bytes).unwrap();
        for line in ndjson_str.lines() {
            if line.is_empty() {
                continue;
            }
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(v.is_object(), "NdJson format: each line must be an object");
        }
        // Both formats must produce the same number of objects per batch
        let json_count = json_str.lines().filter(|l| !l.is_empty()).count();
        let ndjson_count = ndjson_str.lines().filter(|l| !l.is_empty()).count();
        assert_eq!(
            json_count, ndjson_count,
            "Json and NdJson must produce the same object count"
        );

        // SSE: data: <object>\n\n per frame
        let result_sse: Vec<_> = BatchFrameStream::new(
            stream::iter(make_frames()),
            StreamFormat::ServerSentEvents,
            10,
        )
        .into_stream()
        .collect()
        .await;
        assert_eq!(result_sse.len(), 1);
        let sse_bytes = result_sse[0].as_ref().unwrap();
        let sse_str = std::str::from_utf8(sse_bytes).unwrap();
        let sse_frames: Vec<&str> = sse_str.split("\n\n").filter(|s| !s.is_empty()).collect();
        assert_eq!(sse_frames.len(), 3);
        for frame_str in sse_frames {
            assert!(frame_str.starts_with("data: "));
            let json_part = &frame_str["data: ".len()..];
            let v: serde_json::Value = serde_json::from_str(json_part).unwrap();
            assert!(v.is_object());
        }

        // Binary: single JSON array
        let result_binary: Vec<_> =
            BatchFrameStream::new(stream::iter(make_frames()), StreamFormat::Binary, 10)
                .into_stream()
                .collect()
                .await;
        assert_eq!(result_binary.len(), 1);
        let binary_bytes = result_binary[0].as_ref().unwrap();
        let v: serde_json::Value = serde_json::from_slice(binary_bytes).unwrap();
        assert!(v.is_array());
        assert_eq!(v.as_array().unwrap().len(), 3);
    }

    /// `create_streaming_response_with_content_type` sets the exact content-type
    /// provided by the caller — specifically `application/x-ndjson` when wrapping
    /// a `BatchFrameStream` that promotes `StreamFormat::Json`.
    #[tokio::test]
    async fn test_create_streaming_response_with_content_type_uses_explicit_type() {
        let frames: Vec<Frame> = (0..2).map(|_| make_skeleton_frame()).collect();
        let batch = BatchFrameStream::new(stream::iter(frames), StreamFormat::Json, 10);
        let expected_ct = batch.content_type();
        assert_eq!(
            expected_ct, "application/x-ndjson",
            "BatchFrameStream with Json format must report application/x-ndjson"
        );

        let response =
            create_streaming_response_with_content_type(batch.into_stream(), expected_ct)
                .expect("response must be built");
        let ct = response
            .headers()
            .get(header::CONTENT_TYPE)
            .expect("Content-Type header must be present")
            .to_str()
            .unwrap();
        assert_eq!(ct, "application/x-ndjson");
    }

    /// `create_streaming_response` uses `format.content_type()` — for
    /// `StreamFormat::Json` this is `application/json`, demonstrating the API gap
    /// that `create_streaming_response_with_content_type` was introduced to close.
    #[tokio::test]
    async fn test_create_streaming_response_uses_format_content_type() {
        let frames: Vec<Frame> = (0..1).map(|_| make_skeleton_frame()).collect();
        let batch = BatchFrameStream::new(stream::iter(frames), StreamFormat::Json, 10);
        let response = create_streaming_response(batch.into_stream(), StreamFormat::Json)
            .expect("response must be built");
        let ct = response
            .headers()
            .get(header::CONTENT_TYPE)
            .expect("Content-Type header must be present")
            .to_str()
            .unwrap();
        // Without the new helper, the caller is stuck with application/json.
        assert_eq!(ct, "application/json");
    }

    /// `sonic_rs::to_vec` must stay parse-equivalent to `serde_json::to_vec` for
    /// the range of JSON shapes a serialized [`Frame`] can produce — the two
    /// encoders are not guaranteed byte-identical (e.g. float formatting), so
    /// this asserts round-trip equivalence per edge case and records where the
    /// raw bytes happen to diverge (informational, not a failure).
    #[test]
    fn test_sonic_rs_matches_serde_json_semantics() {
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("empty_object", serde_json::json!({})),
            ("empty_array", serde_json::json!([])),
            ("null", serde_json::Value::Null),
            (
                "unicode_and_escapes",
                serde_json::json!({
                    "s": "héllo \"quoted\" \n \t \u{0} emoji \u{1F600} \u{2028}"
                }),
            ),
            (
                "numbers",
                serde_json::json!({
                    "u64_max": u64::MAX,
                    "i64_min": i64::MIN,
                    "zero": 0,
                    "neg_zero_float": -0.0_f64,
                    "integral_float": 1.0_f64,
                    "fractional": 1234.567890123_f64,
                    "small_exp": 1.5e-10_f64,
                    "large_exp": 1.5e300_f64,
                }),
            ),
            (
                "nested",
                serde_json::json!({
                    "a": [1, 2, {"b": [null, true, false, "x"]}],
                    "c": {}
                }),
            ),
        ];

        for (name, value) in cases {
            let serde_bytes = serde_json::to_vec(&value).expect("serde_json must serialize");
            let sonic_bytes = sonic_rs::to_vec(&value).expect("sonic_rs must serialize");

            let serde_roundtrip: serde_json::Value =
                serde_json::from_slice(&serde_bytes).expect("serde_json bytes must parse");
            let sonic_roundtrip: serde_json::Value =
                serde_json::from_slice(&sonic_bytes).expect("sonic_rs bytes must parse");

            assert_eq!(
                serde_roundtrip, sonic_roundtrip,
                "case `{name}`: sonic_rs and serde_json must be semantically equivalent"
            );

            if serde_bytes != sonic_bytes {
                eprintln!(
                    "note: case `{name}` byte output differs (semantically equal) — \
                     serde_json={:?} sonic_rs={:?}",
                    String::from_utf8_lossy(&serde_bytes),
                    String::from_utf8_lossy(&sonic_bytes)
                );
            }
        }
    }
}
