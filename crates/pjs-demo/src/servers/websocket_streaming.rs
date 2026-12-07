//! WebSocket streaming server demonstrating real-time PJS delivery
//!
//! This server provides WebSocket endpoints for streaming PJS data
//! with priority-based frame delivery and compression support.

use crate::utils::trigger_on_ctrl_c;
use axum::{
    Json, Router,
    extract::{
        Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{Html, Response},
    routing::{get, post},
};
use futures::{sink::SinkExt, stream::StreamExt};
use pjson_rs::{
    ApplicationError, ApplicationResult, DomainError, DomainResult,
    compression::SchemaCompressor,
    domain::value_objects::SessionId,
    infrastructure::http::{ConnectionLimits, ShutdownConfig, serve_with_limits},
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroUsize,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{sync::watch, time::sleep};
use tracing::{error, info, warn};

/// WebSocket streaming server state
#[derive(Clone)]
pub struct AppState {
    active_sessions: Arc<Mutex<HashMap<SessionId, SessionInfo>>>,
    compressor: Arc<SchemaCompressor>,
    server_started_at: Instant,
    totals: Arc<LifetimeTotals>,
    /// Address advertised in the `websocket_url` of new sessions.
    public_addr: SocketAddr,
}

const DEFAULT_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3001);

/// Frames and bytes delivered over the server's whole lifetime; unlike the
/// per-session map they survive session removal, so `/metrics` stays monotonic.
#[derive(Debug, Default)]
struct LifetimeTotals {
    frames: AtomicU64,
    bytes: AtomicU64,
}

/// Information about active streaming session
#[derive(Debug, Clone)]
struct SessionInfo {
    /// When this session was created, used to report session age in `/metrics`.
    started_at: Instant,
    /// Whether a WebSocket connection has already claimed this session.
    ///
    /// Guards against a TOCTOU double-bind: without this, two concurrent
    /// upgrade requests for the same `session_id` could both pass a plain
    /// existence check and both attach a stream to it.
    bound: bool,
    config: StreamConfig,
}

/// Outcome of attempting to atomically claim a session for one WebSocket connection.
enum SessionBind {
    /// The session existed and was unbound; it is now claimed by the caller.
    Bound,
    /// The session exists but another connection already claimed it.
    AlreadyBound,
    /// No session with this id exists.
    NotFound,
}

/// Largest accepted per-frame delay; bounds how long one stream can be held open per frame.
const MAX_FRAME_DELAY_MS: u64 = 5000;
const DEFAULT_MAX_FRAMES: NonZeroUsize = NonZeroUsize::new(1000).unwrap();

/// Delay between frames in milliseconds, validated to `0..=5000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct FrameDelay(u64);

impl TryFrom<u64> for FrameDelay {
    type Error = String;

    fn try_from(millis: u64) -> Result<Self, String> {
        if millis > MAX_FRAME_DELAY_MS {
            return Err(format!(
                "frame_delay_ms must be at most {MAX_FRAME_DELAY_MS}"
            ));
        }
        Ok(Self(millis))
    }
}

impl From<FrameDelay> for u64 {
    fn from(delay: FrameDelay) -> Self {
        delay.0
    }
}

impl FrameDelay {
    fn as_duration(self) -> Duration {
        Duration::from_millis(self.0)
    }
}

/// WebSocket streaming configuration.
///
/// Every field is applied by the streaming path; omitted fields take their
/// defaults and unknown fields are rejected.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StreamConfig {
    /// Frames below this priority are not sent
    priority_threshold: u8,
    /// Compress low-priority and large frames
    enable_compression: bool,
    /// Delay after each frame, in milliseconds (at most 5000)
    frame_delay_ms: FrameDelay,
    /// Maximum frames to send
    max_frames: NonZeroUsize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            priority_threshold: 50,
            enable_compression: true,
            frame_delay_ms: FrameDelay(10),
            max_frames: DEFAULT_MAX_FRAMES,
        }
    }
}

/// Streaming request payload
#[derive(Debug, Deserialize)]
pub struct StreamRequest {
    data_type: String,
    #[serde(default)]
    config: StreamConfig,
}

/// Streaming response with session info
#[derive(Debug, Serialize)]
pub struct StreamResponse {
    session_id: String,
    websocket_url: String,
    config: StreamConfig,
}

/// Delivery control state of an active `stream_data` task.
///
/// Sent over a `watch` channel from the WebSocket receive loop to `stream_data`;
/// only the latest value matters, which fits "pause"/"resume" signaling where
/// intermediate commands sent while no one is listening can be dropped.
///
/// A struct (rather than a bare `Running`/`Paused` enum) so a future control
/// field can be added without silently un-pausing a stream that was paused
/// when the new field's update was sent — `watch` is latest-wins, so a bare
/// enum would have no way to represent "paused, with an unrelated update".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct StreamControl {
    paused: bool,
}

/// Client-issued command parsed from an incoming WebSocket `Message::Text` frame.
///
/// Example wire format: `{"command":"pause"}` or `{"command":"resume"}`.
///
/// Variants use empty-brace struct syntax rather than plain unit variants: serde's
/// internally-tagged enum derive only enforces `deny_unknown_fields` for struct
/// variants, so a plain unit variant would silently accept
/// `{"command":"pause","extra":true}` as `Pause` instead of rejecting it (see #428).
/// As a side effect, a bare JSON array like `["pause"]` — previously accepted as
/// `Pause` since serde reads array element 0 as the tag — is now rejected too.
#[derive(Debug, Deserialize)]
#[serde(tag = "command", rename_all = "lowercase", deny_unknown_fields)]
enum ClientCommand {
    Pause {},
    Resume {},
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            active_sessions: Arc::new(Mutex::new(HashMap::new())),
            compressor: Arc::new(SchemaCompressor::new()),
            server_started_at: Instant::now(),
            totals: Arc::new(LifetimeTotals::default()),
            public_addr: DEFAULT_ADDR,
        }
    }

    /// Register a new streaming session, created via `POST /stream`.
    pub fn add_session(&self, session_id: SessionId) {
        self.add_session_with_config(session_id, StreamConfig::default());
    }

    fn add_session_with_config(&self, session_id: SessionId, config: StreamConfig) {
        let mut sessions = self.active_sessions.lock().unwrap();
        sessions.insert(
            session_id,
            SessionInfo {
                started_at: Instant::now(),
                bound: false,
                config,
            },
        );
    }

    fn remove_session(&self, session_id: &SessionId) {
        let mut sessions = self.active_sessions.lock().unwrap();
        sessions.remove(session_id);
    }

    /// Atomically check that `session_id` exists and is not yet bound to a
    /// WebSocket connection, and if so, claim it in the same lock hold.
    fn try_bind_session(&self, session_id: &SessionId) -> SessionBind {
        let mut sessions = self.active_sessions.lock().unwrap();
        match sessions.get_mut(session_id) {
            None => SessionBind::NotFound,
            Some(session) if session.bound => SessionBind::AlreadyBound,
            Some(session) => {
                session.bound = true;
                SessionBind::Bound
            }
        }
    }

    fn session_config(&self, session_id: &SessionId) -> Option<StreamConfig> {
        let sessions = self.active_sessions.lock().unwrap();
        sessions
            .get(session_id)
            .map(|session| session.config.clone())
    }

    fn record_frame_sent(&self, bytes_sent: u64) {
        self.totals.frames.fetch_add(1, Ordering::Relaxed);
        self.totals.bytes.fetch_add(bytes_sent, Ordering::Relaxed);
    }
}

/// Build the router for the WebSocket streaming demo server.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/", get(index_page))
        .route("/stream", post(create_stream))
        .route("/ws/{session_id}", get(ws_upgrade))
        .route("/health", get(health_check))
        .route("/metrics", get(metrics))
        .with_state(state)
}

/// Run the WebSocket streaming demo server on `addr`; port 0 picks a free one.
///
/// # Errors
///
/// Returns an error if the TCP listener cannot bind, or if the server fails while serving.
pub async fn run(addr: SocketAddr) -> ApplicationResult<()> {
    let bind_error = |e: std::io::Error| {
        ApplicationError::from(DomainError::Logic(format!(
            "Failed to bind to address: {e}"
        )))
    };
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(bind_error)?;
    let local = listener.local_addr().map_err(bind_error)?;
    let mut app_state = AppState::new();
    app_state.public_addr = local;

    info!("WebSocket streaming server running on http://{local}");
    info!("WebSocket endpoint: ws://{local}/ws/{{session_id}}");

    let mut limits = ConnectionLimits::default();
    limits.max_connection_duration = None;
    let shutdown = ShutdownConfig::default();
    trigger_on_ctrl_c(shutdown.signal.clone());
    let outcome = serve_with_limits(listener, app(app_state), limits, shutdown)
        .await
        .map_err(|e| ApplicationError::from(DomainError::Logic(format!("Server error: {e}"))))?;
    info!(?outcome, "server stopped");

    Ok(())
}

/// Serve the main HTML page
async fn index_page() -> Html<&'static str> {
    Html(include_str!("../static/performance_comparison.html"))
}

/// Create new streaming session
async fn create_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<StreamRequest>,
) -> Result<Json<StreamResponse>, StatusCode> {
    let session_id = SessionId::new();
    let config = request.config;

    state.add_session_with_config(session_id, config.clone());

    info!(
        "Created streaming session {} for data type: {}",
        session_id, request.data_type
    );

    let response = StreamResponse {
        session_id: session_id.to_string(),
        websocket_url: format!(
            "ws://{}/ws/{session_id}",
            websocket_authority(state.public_addr, &headers)
        ),
        config,
    };

    Ok(Json(response))
}

/// The `host:port` a client can connect to: a wildcard bind address is not one,
/// so the host the client used for this request replaces it.
fn websocket_authority(public_addr: SocketAddr, headers: &HeaderMap) -> String {
    if !public_addr.ip().is_unspecified() {
        return public_addr.to_string();
    }
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .map_or_else(
            || SocketAddr::from((Ipv4Addr::LOCALHOST, public_addr.port())).to_string(),
            str::to_owned,
        )
}

/// Validate and atomically claim the path-bound session, then upgrade the connection.
///
/// Rejects the upgrade with `400 Bad Request` when `session_id` is not a
/// well-formed session identifier, `404 Not Found` when it is unknown to
/// `state` (e.g. never created via `POST /stream`, or already closed), and
/// `409 Conflict` when another connection already claimed it — sessions are
/// single-owner, not fan-out.
async fn ws_upgrade(
    Path(session_id): Path<String>,
    State(state): State<AppState>,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    let session_id = SessionId::from_string(&session_id).map_err(|_| StatusCode::BAD_REQUEST)?;

    match state.try_bind_session(&session_id) {
        SessionBind::NotFound => return Err(StatusCode::NOT_FOUND),
        SessionBind::AlreadyBound => return Err(StatusCode::CONFLICT),
        SessionBind::Bound => {}
    }

    Ok(ws.on_upgrade(move |socket| handle_websocket(socket, state, session_id)))
}

/// Handle WebSocket connection
async fn handle_websocket(socket: WebSocket, state: AppState, session_id: SessionId) {
    info!(
        "WebSocket connection established for session: {}",
        session_id
    );

    let (mut sender, mut receiver) = socket.split();

    let (cmd_tx, cmd_rx) = watch::channel(StreamControl::default());

    // Start streaming task
    let streaming_state = state.clone();
    let streaming_session_id = session_id;
    let mut streaming_task = tokio::spawn(async move {
        if let Err(e) =
            stream_data(&mut sender, streaming_state, streaming_session_id, cmd_rx).await
        {
            error!(
                "Streaming error for session {}: {}",
                streaming_session_id, e
            );
        }
    });

    // Handle incoming messages
    let receive_session_id = session_id;
    let mut receive_task = tokio::spawn(async move {
        while let Some(msg) = receiver.next().await {
            match msg {
                Ok(Message::Text(text)) => match serde_json::from_str::<ClientCommand>(&text) {
                    Ok(ClientCommand::Pause {}) => {
                        if cmd_tx.send(StreamControl { paused: true }).is_err() {
                            warn!(
                                "Session {} received pause but its stream already ended",
                                receive_session_id
                            );
                        } else {
                            info!("Session {} paused by client", receive_session_id);
                        }
                    }
                    Ok(ClientCommand::Resume {}) => {
                        if cmd_tx.send(StreamControl { paused: false }).is_err() {
                            warn!(
                                "Session {} received resume but its stream already ended",
                                receive_session_id
                            );
                        } else {
                            info!("Session {} resumed by client", receive_session_id);
                        }
                    }
                    Err(e) => {
                        warn!(
                            "Ignoring malformed command from session {}: {} ({})",
                            receive_session_id, text, e
                        );
                    }
                },
                Ok(Message::Binary(_)) => {
                    warn!("Received unexpected binary message");
                }
                Ok(Message::Close(_)) => {
                    info!("WebSocket connection closed by client");
                    break;
                }
                Err(e) => {
                    error!("WebSocket error: {}", e);
                    break;
                }
                _ => {}
            }
        }
    });

    // Wait for either task to complete, then abort the other so it doesn't
    // keep running (and logging) against a session that's about to be removed.
    tokio::select! {
        _ = &mut streaming_task => {
            info!("Streaming completed for session: {}", session_id);
            receive_task.abort();
        }
        _ = &mut receive_task => {
            info!("Receive task completed for session: {}", session_id);
            streaming_task.abort();
        }
    }

    state.remove_session(&session_id);
}

/// Stream PJS data through WebSocket
async fn stream_data(
    sender: &mut futures::stream::SplitSink<WebSocket, Message>,
    state: AppState,
    session_id: SessionId,
    mut cmd_rx: watch::Receiver<StreamControl>,
) -> DomainResult<()> {
    // Generate sample data
    let sample_data = generate_sample_streaming_data();

    // Create simple frames from sample data for demonstration
    let config = state.session_config(&session_id).unwrap_or_default();
    let frames: Vec<_> = create_demo_frames(&sample_data)?
        .into_iter()
        .filter(|frame| frame.priority.value() >= config.priority_threshold)
        .take(config.max_frames.get())
        .collect();

    info!(
        "Streaming {} frames for session: {}",
        frames.len(),
        session_id
    );

    // Send frames in priority order
    for (index, frame) in frames.iter().enumerate() {
        wait_while_paused(&mut cmd_rx).await;

        // Apply compression if enabled
        let compress = config.enable_compression && should_compress(frame);
        let compressed_data = if compress {
            match state.compressor.compress(&frame.data) {
                Ok(compressed) => compressed.data,
                Err(e) => {
                    warn!("Compression failed: {}, using original data", e);
                    frame.data.clone()
                }
            }
        } else {
            frame.data.clone()
        };

        // Create WebSocket message
        let message_data = serde_json::json!({
            "@type": "pjs_frame",
            "@session_id": session_id.to_string(),
            "@frame_index": index,
            "@priority": frame.priority.value(),
            "@compressed": compress,
            "@timestamp": jiff::Timestamp::now(),
            "data": compressed_data
        });

        let message_text = serde_json::to_string(&message_data)
            .map_err(|e| format!("Failed to serialize frame: {e}"))?;

        // Send frame
        if let Err(e) = sender
            .send(Message::Text(message_text.clone().into()))
            .await
        {
            error!("Failed to send frame: {}", e);
            break;
        }

        // Update session statistics
        state.record_frame_sent(message_text.len() as u64);

        sleep(config.frame_delay_ms.as_duration()).await;

        info!(
            "Sent frame {} with priority {} for session: {}",
            index,
            frame.priority.value(),
            session_id
        );
    }

    // A pause requested after the last frame but before completion should
    // still hold back the completion signal.
    wait_while_paused(&mut cmd_rx).await;

    // Send completion signal
    let completion_message = serde_json::json!({
        "@type": "stream_complete",
        "@session_id": session_id.to_string(),
        "@total_frames": frames.len(),
        "@timestamp": jiff::Timestamp::now()
    });

    if let Ok(completion_text) = serde_json::to_string(&completion_message) {
        let _ = sender.send(Message::Text(completion_text.into())).await;
    }

    info!("Streaming completed for session: {}", session_id);
    Ok(())
}

/// Block the caller until `cmd_rx` reports `paused: false`.
///
/// A closed channel means the receive loop ended, so fall through and treat
/// the stream as resumed rather than blocking forever.
async fn wait_while_paused(cmd_rx: &mut watch::Receiver<StreamControl>) {
    while cmd_rx.borrow().paused {
        if cmd_rx.changed().await.is_err() {
            break;
        }
    }
}

/// Create demo frames from JSON data.
///
/// Expects the shape produced by [`generate_sample_streaming_data`], which
/// nests all streamable fields one level down under a `"dashboard"` key.
fn create_demo_frames(data: &JsonValue) -> DomainResult<Vec<pjson_rs::stream::StreamFrame>> {
    use pjson_rs::domain::Priority;
    use std::collections::HashMap;

    let mut frames = Vec::new();

    if let Some(JsonValue::Object(obj)) = data.get("dashboard") {
        for (key, value) in obj {
            let priority = match key.as_str() {
                "title" | "last_updated" => {
                    Priority::new(255).unwrap_or_else(|_| Priority::new(128).unwrap())
                } // Critical
                "critical_metrics" => {
                    Priority::new(200).unwrap_or_else(|_| Priority::new(128).unwrap())
                } // High
                "user_activity" => {
                    Priority::new(150).unwrap_or_else(|_| Priority::new(128).unwrap())
                } // Medium-high
                "system_stats" => {
                    Priority::new(100).unwrap_or_else(|_| Priority::new(128).unwrap())
                } // Medium
                _ => Priority::new(50).unwrap_or_else(|_| Priority::new(128).unwrap()), // Low
            };

            let frame = pjson_rs::stream::StreamFrame {
                data: value.clone(),
                priority,
                metadata: {
                    let mut meta = HashMap::new();
                    meta.insert("field_name".to_string(), key.clone());
                    meta.insert("timestamp".to_string(), jiff::Timestamp::now().to_string());
                    meta
                },
            };

            frames.push(frame);
        }
    }

    // Sort by priority (highest first)
    frames.sort_by_key(|a| std::cmp::Reverse(a.priority.value()));

    Ok(frames)
}

/// Check if frame should be compressed
fn should_compress(frame: &pjson_rs::stream::StreamFrame) -> bool {
    // Compress frames with lower priority or larger payloads
    frame.priority.value() < 128
        || serde_json::to_string(&frame.data).unwrap_or_default().len() > 1000
}

/// Generate sample data for streaming demonstration
fn generate_sample_streaming_data() -> JsonValue {
    use crate::data::{DatasetSize, analytics, ecommerce, social};

    serde_json::json!({
        "dashboard": {
            "title": "Real-time Analytics Dashboard",
            "last_updated": jiff::Timestamp::now(),
            "analytics_data": analytics::generate_realtime_data(DatasetSize::Medium),
            "ecommerce_data": ecommerce::generate_ecommerce_data(DatasetSize::Medium),
            "social_data": social::generate_social_data(DatasetSize::Medium),
            "summary": {
                "total_users": 12345,
                "active_sessions": 856,
                "revenue_today": 45000.50
            }
        }
    })
}

/// Health check endpoint
async fn health_check() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "healthy",
        "server": "websocket-streaming",
        "timestamp": jiff::Timestamp::now()
    }))
}

/// Metrics endpoint
async fn metrics(State(state): State<AppState>) -> Json<serde_json::Value> {
    let sessions = state.active_sessions.lock().unwrap();
    let session_count = sessions.len();
    let total_frames = state.totals.frames.load(Ordering::Relaxed);
    let total_bytes = state.totals.bytes.load(Ordering::Relaxed);
    let avg_session_age_seconds = if session_count > 0 {
        sessions
            .values()
            .map(|s| s.started_at.elapsed().as_secs_f64())
            .sum::<f64>()
            / session_count as f64
    } else {
        0.0
    };

    Json(serde_json::json!({
        "active_sessions": session_count,
        "total_frames_sent": total_frames,
        "total_bytes_sent": total_bytes,
        "average_session_age_seconds": avg_session_age_seconds,
        "server_uptime_seconds": state.server_started_at.elapsed().as_secs(),
        "timestamp": jiff::Timestamp::now()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_bind_address_is_not_advertised() {
        let wildcard = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 3001));
        let mut headers = HeaderMap::new();
        assert_eq!(websocket_authority(wildcard, &headers), "127.0.0.1:3001");

        headers.insert(header::HOST, "demo.local:3001".parse().unwrap());
        assert_eq!(websocket_authority(wildcard, &headers), "demo.local:3001");

        let concrete = SocketAddr::from((Ipv4Addr::LOCALHOST, 4000));
        assert_eq!(websocket_authority(concrete, &headers), "127.0.0.1:4000");
    }
}
