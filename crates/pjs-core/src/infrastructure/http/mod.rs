//! HTTP transport implementations

pub mod auth;
pub mod axum_adapter;
pub(crate) mod body_budget;
pub(crate) mod extract;
pub mod handlers;
pub(crate) mod headers;
#[cfg(feature = "metrics")]
pub mod metrics;
pub mod middleware;
pub(crate) mod request_budget;
pub(crate) mod response_budget;
#[cfg(feature = "http-server")]
pub mod serve;
#[cfg(feature = "http-server")]
pub mod shutdown;
pub mod streaming;

pub use axum_adapter::{
    CreateSessionRequest, CreateSessionResponse, DEFAULT_MAX_REQUEST_BYTES,
    DEFAULT_MAX_RESPONSE_BYTES, HttpServerConfig, PjsAppState, PjsError, StartStreamRequest,
    create_pjs_router, create_pjs_router_with_config, create_pjs_router_with_rate_limit,
    create_pjs_router_with_rate_limit_and_config,
};
#[cfg(feature = "http-server")]
pub use axum_adapter::{create_pjs_router_with_auth, create_pjs_router_with_rate_limit_and_auth};
pub use middleware::{RateLimitMiddleware, TrustedProxyConfig};
#[cfg(feature = "http-server")]
pub use serve::{ConnectionLimits, HeaderSizeLimit, serve_with_limits};
#[cfg(feature = "http-server")]
pub use shutdown::{DrainTimeout, ShutdownConfig, ShutdownOutcome, ShutdownSignal};
pub use streaming::{
    BatchFrameStream, StreamFormat, StreamTransportError, create_streaming_response,
    create_streaming_response_with_content_type,
};
