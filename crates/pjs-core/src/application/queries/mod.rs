//! Queries - Read operations that don't change system state

use crate::application::dto::{PriorityDto, SessionIdDto, StreamIdDto};
use crate::domain::aggregates::stream_session::{
    serialize_all_without_owner, serialize_without_owner,
};
use crate::domain::{
    SessionState,
    aggregates::{
        StreamSession,
        stream_session::{SessionHealth, SessionStats},
    },
    entities::{Frame, Stream},
    principal::Principal,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Check that `principal` owns a session.
///
/// Succeeds only for the owner. An unknown session and a foreign one fail with
/// the same [`ApplicationError::NotFound`](crate::application::ApplicationError),
/// so existence does not leak.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizeSessionAccessQuery {
    /// Identifier of the session being accessed.
    pub session_id: SessionIdDto,
    /// Who is accessing it.
    pub principal: Principal,
}

/// Get session information by ID
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSessionQuery {
    /// Identifier of the session to retrieve.
    pub session_id: SessionIdDto,
}

/// Get all active sessions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetActiveSessionsQuery {
    /// Only sessions of this principal are returned. The repository's scan limit
    /// is applied across all owners, so results may be incomplete on a server
    /// holding more sessions than that limit.
    pub owner: Principal,
    /// Maximum number of sessions to return.
    pub limit: Option<usize>,
    /// Number of sessions to skip before returning results.
    pub offset: Option<usize>,
}

/// Get stream information by ID
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetStreamQuery {
    /// Identifier of the parent session.
    pub session_id: SessionIdDto,
    /// Identifier of the stream to retrieve.
    pub stream_id: StreamIdDto,
}

/// Get session health status
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSessionHealthQuery {
    /// Identifier of the session whose health is being queried.
    pub session_id: SessionIdDto,
}

/// Get frames for a stream with filtering
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetStreamFramesQuery {
    /// Identifier of the parent session.
    pub session_id: SessionIdDto,
    /// Identifier of the stream whose frames are being queried.
    pub stream_id: StreamIdDto,
    /// Return only frames whose sequence number is greater than this value.
    pub since_sequence: Option<u64>,
    /// Return only frames whose priority satisfies this filter.
    pub priority_filter: Option<PriorityDto>,
    /// Maximum number of frames to return.
    pub limit: Option<usize>,
}

/// Get session statistics and metrics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSessionStatsQuery {
    /// Identifier of the session whose statistics are being queried.
    pub session_id: SessionIdDto,
}

/// Which sessions system statistics cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatsScope {
    /// Every session; for operator views such as metrics.
    All,
    /// The sessions of one principal.
    OwnedBy(Principal),
}

/// Statistics over the sessions the repository currently retains.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GetSystemStatsQuery {
    /// Whose sessions to count. The repository's scan limit spans all owners.
    pub scope: StatsScope,
}

/// Search sessions by criteria
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchSessionsQuery {
    /// Only sessions of this principal are searched, within the same cross-owner
    /// scan limit as [`GetActiveSessionsQuery`].
    pub owner: Principal,
    /// Filters that returned sessions must satisfy.
    pub filters: SessionFilters,
    /// Field to order results by.
    pub sort_by: Option<SessionSortField>,
    /// Direction of the sort applied to `sort_by`.
    pub sort_order: Option<SortOrder>,
    /// Maximum number of sessions to return.
    pub limit: Option<usize>,
    /// Number of sessions to skip before returning results.
    pub offset: Option<usize>,
}

/// Session filtering criteria
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionFilters {
    /// Match sessions whose state equals this value exactly (case-sensitive, no
    /// substring matching — e.g. `SessionState::Active`, not `"active"` or `"activ"`).
    /// Accepted spellings are exactly [`SessionState`]'s serialized variant names:
    /// `Initializing`, `Active`, `Closing`, `Completed`, `Failed`, `Expired`.
    pub state: Option<SessionState>,
    /// Match sessions created at or after this timestamp.
    pub created_after: Option<Timestamp>,
    /// Match sessions created at or before this timestamp.
    pub created_before: Option<Timestamp>,
    /// Match sessions whose client info contains this string.
    pub client_info: Option<String>,
    /// Match sessions that currently have (or do not have) active streams.
    pub has_active_streams: Option<bool>,
}

/// Sort order, owned by the domain port like [`SessionSortField`].
pub use crate::domain::ports::SortOrder;

/// Fields to sort sessions by.
///
/// Re-exported from the domain layer: [`SessionPagination`](crate::domain::ports::SessionPagination)
/// consumes the same type directly, so a query's `sort_by` needs no conversion
/// before reaching the repository port.
pub use crate::domain::ports::SessionSortField;

/// Response for session queries.
///
/// Serialize only: the encoding omits the session's owner, so decoding it could
/// only invent one.
///
/// ```compile_fail
/// fn decodable<T: serde::de::DeserializeOwned>() {}
/// decodable::<pjson_rs::application::queries::SessionResponse>();
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct SessionResponse {
    /// The retrieved session aggregate; its owner is not serialized.
    #[serde(serialize_with = "serialize_without_owner")]
    pub session: StreamSession,
}

/// Response for multiple sessions queries.
///
/// Serialize only, for the reason given on [`SessionResponse`].
///
/// ```compile_fail
/// fn decodable<T: serde::de::DeserializeOwned>() {}
/// decodable::<pjson_rs::application::queries::SessionsResponse>();
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct SessionsResponse {
    /// Sessions returned in this page; their owners are not serialized.
    #[serde(serialize_with = "serialize_all_without_owner")]
    pub sessions: Vec<StreamSession>,
    /// Total number of sessions matching the query, ignoring pagination.
    pub total_count: usize,
    /// Whether more sessions exist beyond this page.
    pub has_more: bool,
}

/// Response for stream queries
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamResponse {
    /// The retrieved stream entity.
    pub stream: Stream,
}

/// Response for frame queries
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FramesResponse {
    /// Frames returned in this page.
    pub frames: Vec<Frame>,
    /// Total number of frames matching the query, ignoring pagination.
    pub total_count: usize,
}

/// Response for health queries
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Health snapshot of the session.
    pub health: SessionHealth,
}

/// Response for session stats queries
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatsResponse {
    /// Identifier of the session whose statistics are reported.
    pub session_id: SessionIdDto,
    /// Aggregate domain statistics for the session.
    pub stats: SessionStats,
    /// Number of streams currently attached to the session.
    pub stream_count: usize,
    /// Number of streams currently in an active state.
    pub active_stream_count: usize,
    /// Timestamp when the session was created.
    pub created_at: Timestamp,
    /// Timestamp when the session was last updated.
    pub updated_at: Timestamp,
    /// Duration in milliseconds since session creation, or `None` if not yet completed.
    pub duration_ms: Option<i64>,
}

/// System statistics response.
///
/// A snapshot of the sessions the repository retains (closed ones included until
/// they are removed), not lifetime counters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatsResponse {
    /// Retained sessions.
    pub total_sessions: u64,
    /// Retained sessions that are active.
    pub active_sessions: u64,
    /// Streams created by the retained sessions.
    pub total_streams: u64,
    /// Streams of the retained sessions that are active.
    pub active_streams: u64,
    /// Frames emitted by the retained sessions.
    pub total_frames: u64,
    /// Payload bytes emitted by the retained sessions.
    pub total_bytes: u64,
    /// Average lifetime in seconds of the retained completed sessions.
    pub average_session_duration_seconds: f64,
    /// Throughput in frames emitted per second by the sessions in scope.
    pub frames_per_second: f64,
    /// Throughput in payload bytes emitted per second by the sessions in scope.
    pub bytes_per_second: f64,
    /// Number of seconds the system has been running.
    pub uptime_seconds: u64,
    /// Whether the repository's scan limit left sessions out, so the totals are
    /// lower bounds.
    pub scan_limit_reached: bool,
}
