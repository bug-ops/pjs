//! Domain aggregates managing business logic boundaries

pub mod client_info;
pub mod stream_session;

pub use client_info::{ClientInfo, ClientText};
pub use stream_session::{MaxConcurrentStreams, SessionTimeout, StreamSession};
