//! Infrastructure layer - External concerns and adapters
//!
//! Implements infrastructure adapters for databases, HTTP servers,
//! message queues, WebSocket transport, and other external systems.

pub mod adapters;
pub mod bounded_channel;
#[cfg(feature = "http-server")]
pub mod http;
pub mod repositories;
pub mod schema_repository;
#[cfg(any(feature = "websocket-client", feature = "websocket-server"))]
pub mod websocket;

/// Header carrying an API key: read by the HTTP server, sent by the WebSocket client.
#[cfg(any(feature = "http-server", feature = "websocket-client"))]
pub(crate) const API_KEY_HEADER_NAME: &str = "x-pjs-api-key";

pub use adapters::{
    GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore, InMemoryStore,
    MAX_PAGINATION_LIMIT, MAX_PAGINATION_OFFSET, MAX_RESULTS_LIMIT, MAX_SCAN_LIMIT, SessionStore,
    StoredEvent,
};
pub use bounded_channel::{
    ByteBoundedSender, Envelope, SendError, TrySendError, byte_bounded_channel,
};
#[cfg(feature = "http-server")]
pub use http::{
    BatchFrameStream, ConnectionLimits, CreateSessionRequest, CreateSessionResponse, DrainTimeout,
    HeaderSizeLimit, HttpServerConfig, PjsAppState, PjsError, RateLimitMiddleware, ShutdownConfig,
    ShutdownOutcome, ShutdownSignal, StartStreamRequest, StreamFormat, StreamTransportError,
    TrustedProxyConfig, create_pjs_router, create_pjs_router_with_auth,
    create_pjs_router_with_config, create_pjs_router_with_rate_limit,
    create_pjs_router_with_rate_limit_and_auth, create_pjs_router_with_rate_limit_and_config,
    create_streaming_response, create_streaming_response_with_content_type, serve_with_limits,
};
pub use schema_repository::SchemaRepository;
#[cfg(feature = "websocket-server")]
pub use websocket::{
    AdaptiveStreamController, AxumWebSocketTransport, ClientMetrics, ConnectionId,
    CreateSessionError, SecureWebSocketHandler, TicketQuota, TicketTtl, WsTicketLayer,
    WsTicketStore, create_websocket_router, create_ws_ticket_router,
};
#[cfg(feature = "websocket-client")]
pub use websocket::{
    ClosedSession, ConnectTimeout, CredentialTransport, CustomRoots, KeyExchange,
    PjsWebSocketClient, SecretToken, SessionIdleTtl, StreamStats, TrustRoots, UpgradeCredential,
};
#[cfg(any(feature = "websocket-client", feature = "websocket-server"))]
pub use websocket::{PJS_SUBPROTOCOL_V1, StreamOptions, WsMessage};
