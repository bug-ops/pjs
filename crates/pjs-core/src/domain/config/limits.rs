//! Domain layer configuration limits
//!
//! Defines validation constraints for domain-level pagination and query operations.
//! These limits enforce business rules and are independent of infrastructure.
//!
//! # Production Tuning
//!
//! These values are suitable for most deployments. Adjust based on:
//!
//! - **MAX_PAGINATION_LIMIT**: Increase if clients need larger batch fetches.
//!   Monitor memory usage per request (limit * avg_item_size).
//!
//! - **MAX_PAGINATION_OFFSET**: Lower if cursor-based pagination is preferred.
//!   Deep offsets are expensive; consider cursor pagination for offsets > 10,000.
//!
//! # Monitoring Recommendations
//!
//! Track these metrics to tune limits:
//! - `pagination.offset_p99`: If consistently high, clients may need cursor pagination
//! - `pagination.limit_avg`: Optimize batch sizes based on actual usage
//! - `query.scan_limit_reached_rate`: High rate indicates filter criteria too broad

use std::num::NonZeroUsize;

/// Maximum allowed pagination limit per request.
///
/// Prevents single requests from retrieving excessive data.
/// Aligns with industry standards (GitHub API, Stripe use 100-1000).
pub const MAX_PAGINATION_LIMIT: usize = 1_000;

/// Maximum allowed pagination offset.
///
/// Prevents requests that would scan deep into result sets.
/// Beyond this, cursor-based pagination is recommended.
pub const MAX_PAGINATION_OFFSET: usize = 1_000_000;

/// Default maximum number of frames retained per stream by the in-memory
/// `FrameStore`.
///
/// Once a stream accumulates more than this many frames, the oldest are
/// evicted FIFO. Bounds the worst-case memory footprint of frame history
/// (10_000 frames × ~few-KB each ≈ tens of MB per very-long-lived stream).
pub const DEFAULT_FRAME_HISTORY_PER_STREAM: usize = 10_000;

/// Maximum number of frames a single `GenerateFramesCommand` may request.
///
/// Enforced by `CommandValidator::validate_generate_frames` at the
/// application boundary. Well under [`DEFAULT_FRAME_HISTORY_PER_STREAM`], so
/// a single request can never itself evict a stream's frame history.
pub const MAX_FRAMES_PER_REQUEST: usize =
    pjson_rs_domain::entities::source_document::MAX_CHARGED_PATCH_FRAMES;

/// Largest page of stored frames: a full request of patch frames plus the
/// skeleton and completion frames around them.
pub const MAX_FRAMES_PAGE_SIZE: usize = MAX_FRAMES_PER_REQUEST + 2;

/// Finished streams a session retains; beyond it the longest-finished one is
/// evicted, which bounds the memory of a long-lived session.
pub const MAX_FINISHED_STREAMS_PER_SESSION: usize = 100;

/// Maximum allowed session timeout (7 days).
///
/// Enforced by `SessionTimeout`'s validating constructor, so every
/// `SessionConfig` is in range. The 7-day ceiling is an operational choice, not a correctness requirement —
/// sessions are not meant to be long-lived resources.
pub const MAX_SESSION_TIMEOUT_SECONDS: u64 = 604_800;

/// Default number of sessions the in-memory repository holds, ended ones
/// included.
///
/// Equal to the repository's scan limit, so list and stats queries see every
/// retained session.
pub const DEFAULT_MAX_SESSIONS: NonZeroUsize = NonZeroUsize::new(10_000).unwrap();

/// Most bytes the streams of one session may retain, estimated as
/// [`StreamSession::retained_bytes`](crate::domain::aggregates::StreamSession::retained_bytes).
pub const MAX_SESSION_RETAINED_BYTES: usize = 256 * 1024 * 1024;

/// Most bytes the patches of one stream may take in JSON beside their values,
/// estimated as
/// [`SourceDocument::encoded_patch_overhead`](crate::domain::entities::SourceDocument::encoded_patch_overhead).
///
/// A patch carries its whole path, so keys above many values are sent once per
/// value: without this bound a delivery could be thousands of times its
/// document.
pub const MAX_STREAM_PATCH_OVERHEAD_BYTES: usize = 64 * 1024 * 1024;

/// Most bytes the streams of all sessions of a repository may retain, unless
/// configured otherwise.
pub const DEFAULT_MAX_RETAINED_BYTES: NonZeroUsize = NonZeroUsize::new(1024 * 1024 * 1024).unwrap();

/// Maximum number of concurrent streams a single session may be configured
/// with.
///
/// Enforced by `MaxConcurrentStreams`'s validating constructor. Equal to the
/// `high_throughput` preset's ceiling, so no preset is narrowed.
pub const MAX_CONCURRENT_STREAMS_PER_SESSION: usize = 1_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_max_pagination_limit_value() {
        assert_eq!(MAX_PAGINATION_LIMIT, 1_000);
        const { assert!(MAX_PAGINATION_LIMIT > 0) };
    }

    #[test]
    fn test_max_pagination_offset_value() {
        assert_eq!(MAX_PAGINATION_OFFSET, 1_000_000);
        const { assert!(MAX_PAGINATION_OFFSET > 0) };
    }

    #[test]
    fn test_pagination_limit_within_industry_standard() {
        // Industry standard range: 100-1000
        const { assert!(MAX_PAGINATION_LIMIT >= 100) };
        const { assert!(MAX_PAGINATION_LIMIT <= 10_000) };
    }

    #[test]
    fn test_max_frames_per_request_value() {
        assert_eq!(MAX_FRAMES_PER_REQUEST, 1_000);
        const { assert!(MAX_FRAMES_PER_REQUEST > 0) };
        const { assert!(MAX_FRAMES_PER_REQUEST <= DEFAULT_FRAME_HISTORY_PER_STREAM) };
    }

    #[test]
    fn test_max_session_timeout_seconds_fits_signed_duration() {
        assert_eq!(MAX_SESSION_TIMEOUT_SECONDS, 604_800);
        const { assert!(MAX_SESSION_TIMEOUT_SECONDS <= u32::MAX as u64) };
    }
}
