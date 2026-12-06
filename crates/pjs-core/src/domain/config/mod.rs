//! Domain configuration module
//!
//! Contains domain-level configuration constants that define business rules
//! and validation constraints. These are independent of infrastructure.

pub mod limits;

pub use limits::{
    DEFAULT_FRAME_HISTORY_PER_STREAM, MAX_FINISHED_STREAMS_PER_SESSION, MAX_FRAMES_PAGE_SIZE,
    MAX_FRAMES_PER_REQUEST, MAX_PAGINATION_LIMIT, MAX_PAGINATION_OFFSET,
    MAX_SESSION_TIMEOUT_SECONDS,
};
