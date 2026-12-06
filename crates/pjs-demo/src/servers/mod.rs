//! Demo server implementations, exposed as a library for integration testing.
//!
//! Only modules whose router/state are needed by `tests/` are declared here;
//! the other demo binaries under `src/servers/` remain bin-only entry points.

#[expect(
    clippy::unwrap_used,
    reason = "demo server: a poisoned session mutex is unrecoverable"
)]
pub mod websocket_streaming;
