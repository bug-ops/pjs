//! Repository ports for data persistence
//!
//! Supporting types for repository operations. GAT trait definitions are in `super::gat`.
//!
//! # Migration Note
//!
//! async_trait-based repository traits have been removed. Use GAT equivalents from `super::gat`:
//! - `StreamRepositoryGat` - Session storage
//! - `StreamStoreGat` - Stream storage

use crate::domain::{
    DomainResult, SessionState, aggregates::StreamSession, entities::stream::StreamState,
    value_objects::SessionId,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ============================================================================
// Supporting Types
// ============================================================================

// async_trait traits removed - use GAT traits from super::gat instead

// Supporting types for query operations

/// Criteria for session queries
///
/// Built through [`SessionQueryCriteria::builder`], which rejects inconsistent
/// combinations, so every value of this type is already valid.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::SessionState;
/// use pjson_rs::domain::ports::SessionQueryCriteria;
///
/// let criteria = SessionQueryCriteria::builder()
///     .states(vec![SessionState::Active])
///     .exclude_expired(true)
///     .build()?;
/// assert!(criteria.exclude_expired());
///
/// assert!(SessionQueryCriteria::builder().states(vec![]).build().is_err());
/// # Ok::<(), pjson_rs::domain::DomainError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct SessionQueryCriteria {
    states: Option<Vec<SessionState>>,
    created_after: Option<Timestamp>,
    created_before: Option<Timestamp>,
    client_info_pattern: Option<String>,
    has_active_streams: Option<bool>,
    min_stream_count: Option<usize>,
    max_stream_count: Option<usize>,
    exclude_expired: bool,
}

impl SessionQueryCriteria {
    /// Whether `session` satisfies every configured filter.
    ///
    /// The one definition of the filter rules, so that all repository
    /// implementations agree. State filtering uses the effective state, so an
    /// expired session matches `Expired`, not `Active`.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::events::SessionState;
    /// use pjson_rs::domain::ports::SessionQueryCriteria;
    ///
    /// let session = StreamSession::new(SessionConfig::default());
    /// let criteria = SessionQueryCriteria::builder()
    ///     .states(vec![SessionState::Initializing])
    ///     .build()
    ///     .unwrap();
    /// assert!(criteria.matches(&session));
    /// ```
    #[must_use]
    pub fn matches(&self, session: &StreamSession) -> bool {
        let stream_count = session.streams().len();
        self.states()
            .is_none_or(|states| states.contains(session.state()))
            && !(self.exclude_expired() && session.is_expired())
            && self
                .created_after()
                .is_none_or(|after| session.created_at() >= after)
            && self
                .created_before()
                .is_none_or(|before| session.created_at() <= before)
            && self.has_active_streams().is_none_or(|wanted| {
                wanted == session.streams().values().any(|stream| stream.is_active())
            })
            && self
                .min_stream_count()
                .is_none_or(|min| stream_count >= min)
            && self
                .max_stream_count()
                .is_none_or(|max| stream_count <= max)
            && self.client_info_pattern().is_none_or(|pattern| {
                session.client().label.as_ref().is_some_and(|label| {
                    label
                        .as_str()
                        .to_lowercase()
                        .contains(&pattern.to_lowercase())
                })
            })
    }

    /// Starts a builder with no filters set.
    #[must_use]
    pub fn builder() -> SessionQueryCriteriaBuilder {
        SessionQueryCriteriaBuilder::default()
    }

    /// Match sessions whose state is one of these values.
    #[must_use]
    pub fn states(&self) -> Option<&[SessionState]> {
        self.states.as_deref()
    }

    /// Match sessions created at or after this timestamp.
    #[must_use]
    pub fn created_after(&self) -> Option<Timestamp> {
        self.created_after
    }

    /// Match sessions created at or before this timestamp.
    #[must_use]
    pub fn created_before(&self) -> Option<Timestamp> {
        self.created_before
    }

    /// Match sessions whose client info matches this pattern (substring or glob).
    #[must_use]
    pub fn client_info_pattern(&self) -> Option<&str> {
        self.client_info_pattern.as_deref()
    }

    /// When `Some`, match sessions that currently do (or do not) have active streams.
    #[must_use]
    pub fn has_active_streams(&self) -> Option<bool> {
        self.has_active_streams
    }

    /// Minimum number of streams the session must contain.
    #[must_use]
    pub fn min_stream_count(&self) -> Option<usize> {
        self.min_stream_count
    }

    /// Maximum number of streams the session may contain.
    #[must_use]
    pub fn max_stream_count(&self) -> Option<usize> {
        self.max_stream_count
    }

    /// When `true`, exclude sessions past their `expires_at` regardless of `states`.
    #[must_use]
    pub fn exclude_expired(&self) -> bool {
        self.exclude_expired
    }
}

/// Builder for [`SessionQueryCriteria`]; validation happens in [`Self::build`].
#[derive(Debug, Default)]
pub struct SessionQueryCriteriaBuilder {
    criteria: SessionQueryCriteria,
}

impl SessionQueryCriteriaBuilder {
    /// Sets the accepted session states.
    #[must_use]
    pub fn states(mut self, states: Vec<SessionState>) -> Self {
        self.criteria.states = Some(states);
        self
    }

    /// Sets the lower bound on session creation time.
    #[must_use]
    pub fn created_after(mut self, at: Timestamp) -> Self {
        self.criteria.created_after = Some(at);
        self
    }

    /// Sets the upper bound on session creation time.
    #[must_use]
    pub fn created_before(mut self, at: Timestamp) -> Self {
        self.criteria.created_before = Some(at);
        self
    }

    /// Sets the client info pattern.
    #[must_use]
    pub fn client_info_pattern(mut self, pattern: String) -> Self {
        self.criteria.client_info_pattern = Some(pattern);
        self
    }

    /// Requires sessions to have (or not have) active streams.
    #[must_use]
    pub fn has_active_streams(mut self, active: bool) -> Self {
        self.criteria.has_active_streams = Some(active);
        self
    }

    /// Sets the minimum stream count.
    #[must_use]
    pub fn min_stream_count(mut self, count: usize) -> Self {
        self.criteria.min_stream_count = Some(count);
        self
    }

    /// Sets the maximum stream count.
    #[must_use]
    pub fn max_stream_count(mut self, count: usize) -> Self {
        self.criteria.max_stream_count = Some(count);
        self
    }

    /// Excludes sessions past their expiry.
    #[must_use]
    pub fn exclude_expired(mut self, exclude: bool) -> Self {
        self.criteria.exclude_expired = exclude;
        self
    }

    /// Validates the criteria and returns them.
    ///
    /// # Errors
    ///
    /// Returns `DomainError::InvalidInput` if:
    /// - `min_stream_count > max_stream_count`
    /// - `created_after > created_before`
    /// - `states` is empty (leave it unset for no filter)
    pub fn build(self) -> DomainResult<SessionQueryCriteria> {
        use crate::domain::DomainError;

        let c = &self.criteria;
        if let (Some(min), Some(max)) = (c.min_stream_count, c.max_stream_count)
            && min > max
        {
            return Err(DomainError::InvalidInput(format!(
                "min_stream_count ({min}) > max_stream_count ({max})"
            )));
        }

        if let (Some(after), Some(before)) = (c.created_after, c.created_before)
            && after > before
        {
            return Err(DomainError::InvalidInput(
                "created_after cannot be after created_before".to_string(),
            ));
        }

        if c.states.as_ref().is_some_and(Vec::is_empty) {
            return Err(DomainError::InvalidInput(
                "states filter cannot be empty (leave it unset for no filter)".to_string(),
            ));
        }

        Ok(self.criteria)
    }
}

/// Fields by which session query results can be sorted.
///
/// Every variant corresponds to an indexed field on `StreamSession`. Because
/// this is an exhaustive enum rather than a raw field name, an unrecognized
/// sort field is unrepresentable — callers can no longer construct a
/// `Pagination` whose `sort_by` needs runtime whitelist validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionSortField {
    /// Sort by session creation timestamp.
    CreatedAt,
    /// Sort by session last-update timestamp.
    UpdatedAt,
    /// Sort by number of streams attached to the session.
    StreamCount,
    /// Sort by total bytes streamed within the session.
    TotalBytes,
}

/// Pagination parameters, generic over the bounded context's sort-field vocabulary.
///
/// `S` fixes which fields `sort_by` may reference, so a `Pagination<S>` built for one
/// bounded context (e.g. sorted by [`SessionSortField`]) can never be passed to a port
/// expecting a different context's pagination (e.g. one expecting frame sorting) — the
/// guarantee is enforced at the port signature, not at construction; `S` itself carries
/// no bound, so `Pagination<S>` is constructible for any type. Use one of the
/// context-specific aliases rather than this type directly:
///
/// - [`SessionPagination`] — paginating session queries, sorted by [`SessionSortField`].
///
/// `offset` and `limit` are checked once by [`Self::new`]; `sort_by` and `sort_order`
/// carry no invariants and are set with [`Self::with_sort`].
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::ports::{SessionPagination, SessionSortField, SortOrder};
///
/// let pagination = SessionPagination::new(0, 50)?
///     .with_sort(SessionSortField::CreatedAt, SortOrder::Descending);
/// assert_eq!(pagination.limit(), 50);
/// assert!(SessionPagination::new(0, 0).is_err());
/// # Ok::<(), pjson_rs::domain::DomainError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Pagination<S> {
    offset: usize,
    limit: usize,
    sort_by: Option<S>,
    sort_order: SortOrder,
}

impl<S> Default for Pagination<S> {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 50,
            sort_by: None,
            sort_order: SortOrder::Ascending,
        }
    }
}

impl<S> Pagination<S> {
    /// Creates pagination with no sort, validated against the security limits.
    ///
    /// # Errors
    ///
    /// Returns `DomainError::InvalidInput` if:
    /// - `limit` is 0
    /// - `limit` exceeds `MAX_PAGINATION_LIMIT` (1000)
    /// - `offset` exceeds `MAX_PAGINATION_OFFSET` (1_000_000)
    pub fn new(offset: usize, limit: usize) -> DomainResult<Self> {
        use crate::domain::DomainError;
        use crate::domain::config::limits::{MAX_PAGINATION_LIMIT, MAX_PAGINATION_OFFSET};

        if limit == 0 {
            return Err(DomainError::InvalidInput(
                "pagination limit must be at least 1".to_string(),
            ));
        }

        if limit > MAX_PAGINATION_LIMIT {
            return Err(DomainError::InvalidInput(format!(
                "pagination limit {limit} exceeds maximum {MAX_PAGINATION_LIMIT}"
            )));
        }

        if offset > MAX_PAGINATION_OFFSET {
            return Err(DomainError::InvalidInput(format!(
                "pagination offset {offset} exceeds maximum {MAX_PAGINATION_OFFSET}"
            )));
        }

        Ok(Self {
            offset,
            limit,
            ..Self::default()
        })
    }

    /// Sets the sort field and direction.
    #[must_use]
    pub fn with_sort(mut self, sort_by: S, sort_order: SortOrder) -> Self {
        self.sort_by = Some(sort_by);
        self.sort_order = sort_order;
        self
    }

    /// Number of items to skip before returning results.
    #[must_use]
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Maximum number of items to return.
    #[must_use]
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Field to sort by, if any.
    #[must_use]
    pub fn sort_by(&self) -> Option<&S> {
        self.sort_by.as_ref()
    }

    /// Sort direction applied to `sort_by`.
    #[must_use]
    pub fn sort_order(&self) -> &SortOrder {
        &self.sort_order
    }
}

/// [`Pagination`] instantiated for session queries, sorted by [`SessionSortField`].
pub type SessionPagination = Pagination<SessionSortField>;

/// Direction in which results are ordered.
///
/// Serializes as `ascending`/`descending`; deserialization also accepts the
/// `asc`/`desc` aliases used by the HTTP `sort_order` query parameter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    /// Ascending order (smallest first).
    #[serde(alias = "asc")]
    Ascending,
    /// Descending order (largest first).
    #[serde(alias = "desc")]
    Descending,
}

/// Result of session query with metadata
#[derive(Debug, Clone)]
pub struct SessionQueryResult {
    /// Sessions returned in this page.
    pub sessions: Vec<StreamSession>,
    /// Total number of sessions matching the query, ignoring pagination.
    pub total_count: usize,
    /// Whether more sessions exist beyond this page.
    pub has_more: bool,
    /// Wall-clock duration of the query in milliseconds.
    pub query_duration_ms: u64,
    /// Indicates if MAX_SCAN_LIMIT was reached during query execution.
    ///
    /// When true, the query may have missed matching items because the scan
    /// limit was exceeded before all items could be evaluated. Results are
    /// still valid but potentially incomplete.
    pub scan_limit_reached: bool,
}

/// Snapshot of session health
#[derive(Debug, Clone)]
pub struct SessionHealthSnapshot {
    /// Identifier of the session this snapshot describes.
    pub session_id: SessionId,
    /// Aggregate health flag derived from rates and recent activity.
    pub is_healthy: bool,
    /// Number of streams currently in an active state.
    pub active_streams: usize,
    /// Total number of frames emitted by the session.
    pub total_frames: u64,
    /// Timestamp of the most recent activity within the session.
    pub last_activity: Timestamp,
    /// Fraction of recent operations that returned errors, in `[0.0, 1.0]`.
    pub error_rate: f64,
    /// Free-form named metrics captured at snapshot time.
    ///
    /// No key is contractually guaranteed across implementations, but
    /// [`GatInMemoryStreamRepository`](crate::infrastructure::adapters::GatInMemoryStreamRepository)
    /// currently populates:
    /// - `"active_streams"` — same value as [`Self::active_streams`], as `f64`.
    /// - `"total_bytes"` — `SessionStats::total_bytes`, as `f64`.
    /// - `"recent_avg_duration_ms"` — `SessionStats::recent_avg_duration_ms`
    ///   (the recency-weighted EMA, deliberately *not*
    ///   `SessionStats::average_stream_duration_ms`'s lifetime mean — see #458);
    ///   named to match the `SessionStats` field it mirrors so it reads
    ///   unambiguously next to `GET /pjs/sessions/{id}/stats`'s response,
    ///   which serializes `SessionStats` (and both duration fields) verbatim.
    pub metrics: HashMap<String, f64>,
}

/// Non-empty set of stream states for a [`StreamFilter`].
///
/// An empty list would be ambiguous (match nothing or everything), so it is
/// unrepresentable; leave the filter unset to match any state.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::entities::stream::StreamState;
/// use pjson_rs::domain::ports::repositories::NonEmptyStatuses;
///
/// let statuses = NonEmptyStatuses::new(vec![StreamState::Streaming])?;
/// assert_eq!(statuses.as_slice(), [StreamState::Streaming]);
/// assert!(NonEmptyStatuses::new(vec![]).is_err());
/// # Ok::<(), pjson_rs::domain::DomainError>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct NonEmptyStatuses(Vec<StreamState>);

impl NonEmptyStatuses {
    /// Wraps `statuses`.
    ///
    /// # Errors
    ///
    /// Returns `DomainError::InvalidInput` if `statuses` is empty.
    pub fn new(statuses: Vec<StreamState>) -> DomainResult<Self> {
        if statuses.is_empty() {
            return Err(crate::domain::DomainError::InvalidInput(
                "statuses filter cannot be empty (leave it unset for no filter)".to_string(),
            ));
        }
        Ok(Self(statuses))
    }

    /// The statuses, never empty.
    #[must_use]
    pub fn as_slice(&self) -> &[StreamState] {
        &self.0
    }
}

/// Whether a stream must have emitted frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramePresence {
    /// Match streams with at least one frame.
    WithFrames,
    /// Match streams with no frames.
    WithoutFrames,
}

/// Filter for stream queries
///
/// Built through [`StreamFilter::builder`]; the default value matches every stream.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::entities::stream::StreamState;
/// use pjson_rs::domain::ports::repositories::{FramePresence, StreamFilter};
///
/// let filter = StreamFilter::builder()
///     .statuses(vec![StreamState::Streaming])
///     .has_frames(FramePresence::WithFrames)
///     .build()?;
/// assert_eq!(filter.has_frames(), Some(FramePresence::WithFrames));
/// # Ok::<(), pjson_rs::domain::DomainError>(())
/// ```
#[derive(Debug, Clone, Default)]
pub struct StreamFilter {
    statuses: Option<NonEmptyStatuses>,
    created_after: Option<Timestamp>,
    has_frames: Option<FramePresence>,
}

impl StreamFilter {
    /// Starts a builder with no filters set.
    #[must_use]
    pub fn builder() -> StreamFilterBuilder {
        StreamFilterBuilder::default()
    }

    /// Accepted stream statuses, if filtered.
    #[must_use]
    pub fn statuses(&self) -> Option<&NonEmptyStatuses> {
        self.statuses.as_ref()
    }

    /// Lower bound on stream creation time, if filtered.
    #[must_use]
    pub fn created_after(&self) -> Option<Timestamp> {
        self.created_after
    }

    /// Required frame presence, if filtered.
    #[must_use]
    pub fn has_frames(&self) -> Option<FramePresence> {
        self.has_frames
    }
}

/// Builder for [`StreamFilter`]; validation happens in [`Self::build`].
#[derive(Debug, Default)]
pub struct StreamFilterBuilder {
    statuses: Option<Vec<StreamState>>,
    created_after: Option<Timestamp>,
    has_frames: Option<FramePresence>,
}

impl StreamFilterBuilder {
    /// Sets the accepted stream statuses.
    #[must_use]
    pub fn statuses(mut self, statuses: Vec<StreamState>) -> Self {
        self.statuses = Some(statuses);
        self
    }

    /// Sets the lower bound on stream creation time.
    #[must_use]
    pub fn created_after(mut self, at: Timestamp) -> Self {
        self.created_after = Some(at);
        self
    }

    /// Requires streams to have (or not have) frames.
    #[must_use]
    pub fn has_frames(mut self, presence: FramePresence) -> Self {
        self.has_frames = Some(presence);
        self
    }

    /// Validates the filter and returns it.
    ///
    /// # Errors
    ///
    /// Returns `DomainError::InvalidInput` if `statuses` was set to an empty list.
    pub fn build(self) -> DomainResult<StreamFilter> {
        Ok(StreamFilter {
            statuses: self.statuses.map(NonEmptyStatuses::new).transpose()?,
            created_after: self.created_after,
            has_frames: self.has_frames,
        })
    }
}

/// A requested lifecycle transition for a stream, applied by
/// [`StreamStoreGat::update_stream_status`](super::gat::StreamStoreGat::update_stream_status).
///
/// Each variant maps to exactly one `Stream` lifecycle method, so only
/// transitions the entity can perform are representable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTransition {
    /// Start streaming a prepared stream.
    Start,
    /// Mark a streaming stream as completed.
    Complete,
    /// Fail an active stream, recording `reason` verbatim.
    Fail {
        /// Why the stream failed.
        reason: String,
    },
    /// Cancel an active stream.
    Cancel,
}

/// Stream statistics
#[derive(Debug, Clone)]
pub struct StreamStatistics {
    /// Total number of frames emitted by the stream.
    pub total_frames: u64,
    /// Total number of payload bytes emitted by the stream.
    pub total_bytes: u64,
    /// Distribution of frames across priority buckets.
    pub priority_distribution: PriorityDistribution,
    /// Average payload size per frame, in bytes.
    pub avg_frame_size: f64,
    /// Timestamp when the stream was created.
    pub creation_time: Timestamp,
    /// Timestamp when the stream completed, if it has.
    pub completion_time: Option<Timestamp>,
    /// Total processing duration from start to completion, if completed.
    pub processing_duration: Option<std::time::Duration>,
}

// Use the canonical PriorityDistribution from events
pub use crate::domain::events::PriorityDistribution;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DomainError;
    use core::assert_matches;
    use std::time::Duration;

    // Tests for Pagination
    #[test]
    fn test_pagination_default() {
        let pagination = SessionPagination::default();
        assert_eq!(pagination.offset, 0);
        assert_eq!(pagination.limit, 50);
        assert!(pagination.sort_by.is_none());
        assert_eq!(pagination.sort_order, SortOrder::Ascending);
    }

    #[test]
    fn test_pagination_custom() {
        let pagination = SessionPagination {
            offset: 10,
            limit: 100,
            sort_by: Some(SessionSortField::CreatedAt),
            sort_order: SortOrder::Descending,
        };
        assert_eq!(pagination.offset, 10);
        assert_eq!(pagination.limit, 100);
        assert_eq!(pagination.sort_by, Some(SessionSortField::CreatedAt));
        assert_eq!(pagination.sort_order, SortOrder::Descending);
    }

    #[test]
    fn test_pagination_debug() {
        let pagination = SessionPagination::default();
        let debug = format!("{:?}", pagination);
        assert!(debug.contains("Pagination"));
        assert!(debug.contains("offset: 0"));
        assert!(debug.contains("limit: 50"));
    }

    #[test]
    fn test_pagination_clone() {
        let pagination = SessionPagination {
            offset: 5,
            limit: 25,
            sort_by: Some(SessionSortField::UpdatedAt),
            sort_order: SortOrder::Ascending,
        };
        let cloned = pagination.clone();
        assert_eq!(cloned.offset, pagination.offset);
        assert_eq!(cloned.limit, pagination.limit);
        assert_eq!(cloned.sort_by, pagination.sort_by);
        assert_eq!(cloned.sort_order, pagination.sort_order);
    }

    // Tests for Pagination construction
    #[test]
    fn test_pagination_new_zero_limit_rejected() {
        let err = SessionPagination::new(0, 0).unwrap_err();
        assert_matches!(err, DomainError::InvalidInput(_));
        assert!(format!("{}", err).contains("at least 1"));
    }

    #[test]
    fn test_pagination_new_excessive_limit_rejected() {
        let err = SessionPagination::new(0, 10_000).unwrap_err();
        assert!(format!("{}", err).contains("exceeds maximum"));
    }

    #[test]
    fn test_pagination_new_excessive_offset_rejected() {
        let err = SessionPagination::new(2_000_000, 10).unwrap_err();
        assert!(format!("{}", err).contains("offset"));
    }

    #[test]
    fn test_pagination_new_extreme_offset_rejected() {
        let err = SessionPagination::new(usize::MAX, 1).unwrap_err();
        assert!(format!("{}", err).contains("exceeds maximum"));
    }

    #[test]
    fn test_pagination_with_sort_accepts_every_sort_field() {
        for field in [
            SessionSortField::CreatedAt,
            SessionSortField::UpdatedAt,
            SessionSortField::StreamCount,
            SessionSortField::TotalBytes,
        ] {
            let pagination = SessionPagination::new(0, 10)
                .unwrap()
                .with_sort(field, SortOrder::Ascending);
            assert_eq!(pagination.sort_by(), Some(&field));
        }
    }

    /// #494: `SessionSortField` must round-trip through serde using its exact
    /// `snake_case` spellings, matching what `parse_sort_field` in the HTTP
    /// adapter deserializes from a raw query-string value.
    #[test]
    fn test_session_sort_field_serde_round_trip() {
        for (field, expected) in [
            (SessionSortField::CreatedAt, "created_at"),
            (SessionSortField::UpdatedAt, "updated_at"),
            (SessionSortField::StreamCount, "stream_count"),
            (SessionSortField::TotalBytes, "total_bytes"),
        ] {
            let json = serde_json::to_value(field).unwrap();
            assert_eq!(json, serde_json::Value::String(expected.to_string()));

            let round_tripped: SessionSortField = serde_json::from_value(json).unwrap();
            assert_eq!(round_tripped, field);
        }
    }

    /// #494/#492: an unrecognized spelling must fail deserialization — this is the
    /// domain-level guarantee `parse_sort_field` relies on to reject bad `sort_by`
    /// query values with `400` instead of silently accepting them.
    #[test]
    fn test_session_sort_field_rejects_unknown_value() {
        let result: Result<SessionSortField, _> =
            serde_json::from_value(serde_json::Value::String("bogus".to_string()));
        assert!(result.is_err());

        // Missing-underscore spelling: never matched the old hand-rolled `match` either
        // — it fell through to `_ => None` and was silently ignored, never accepted.
        let result: Result<SessionSortField, _> =
            serde_json::from_value(serde_json::Value::String("createdat".to_string()));
        assert!(result.is_err());
    }

    // Tests for SortOrder
    #[test]
    fn test_sort_order_equality() {
        assert_eq!(SortOrder::Ascending, SortOrder::Ascending);
        assert_eq!(SortOrder::Descending, SortOrder::Descending);
        assert_ne!(SortOrder::Ascending, SortOrder::Descending);
    }

    #[test]
    fn test_sort_order_debug() {
        assert_eq!(format!("{:?}", SortOrder::Ascending), "Ascending");
        assert_eq!(format!("{:?}", SortOrder::Descending), "Descending");
    }

    #[test]
    fn test_sort_order_clone() {
        let order = SortOrder::Ascending;
        let cloned = order.clone();
        assert_eq!(order, cloned);
    }

    // Tests for SessionQueryCriteria
    #[test]
    fn test_session_query_criteria_default() {
        let criteria = SessionQueryCriteria::default();
        assert!(criteria.states.is_none());
        assert!(criteria.created_after.is_none());
        assert!(criteria.created_before.is_none());
        assert!(criteria.client_info_pattern.is_none());
        assert!(criteria.has_active_streams.is_none());
        assert!(criteria.min_stream_count.is_none());
        assert!(criteria.max_stream_count.is_none());
    }

    #[test]
    fn test_session_query_criteria_with_states() {
        let criteria = SessionQueryCriteria {
            states: Some(vec![SessionState::Active, SessionState::Initializing]),
            ..Default::default()
        };
        assert!(criteria.states.is_some());
        let states = criteria.states.unwrap();
        assert_eq!(states.len(), 2);
        assert!(states.contains(&SessionState::Active));
    }

    #[test]
    fn test_session_query_criteria_with_time_range() {
        let now = Timestamp::now();
        let criteria = SessionQueryCriteria {
            created_after: Some(now - jiff::SignedDuration::from_hours(1)),
            created_before: Some(now),
            ..Default::default()
        };
        assert!(criteria.created_after.is_some());
        assert!(criteria.created_before.is_some());
    }

    #[test]
    fn test_session_query_criteria_with_stream_counts() {
        let criteria = SessionQueryCriteria {
            min_stream_count: Some(1),
            max_stream_count: Some(10),
            has_active_streams: Some(true),
            ..Default::default()
        };
        assert_eq!(criteria.min_stream_count, Some(1));
        assert_eq!(criteria.max_stream_count, Some(10));
        assert_eq!(criteria.has_active_streams, Some(true));
    }

    #[test]
    fn test_session_query_criteria_debug() {
        let criteria = SessionQueryCriteria::default();
        let debug = format!("{:?}", criteria);
        assert!(debug.contains("SessionQueryCriteria"));
    }

    #[test]
    fn test_session_query_criteria_clone() {
        let criteria = SessionQueryCriteria {
            states: Some(vec![SessionState::Active]),
            client_info_pattern: Some("test*".to_string()),
            ..Default::default()
        };
        let cloned = criteria.clone();
        assert_eq!(cloned.states, criteria.states);
        assert_eq!(cloned.client_info_pattern, criteria.client_info_pattern);
    }

    // Tests for SessionQueryCriteria validation
    #[test]
    fn test_criteria_build_min_greater_than_max_rejected() {
        let err = SessionQueryCriteria::builder()
            .min_stream_count(10)
            .max_stream_count(5)
            .build()
            .unwrap_err();
        assert_matches!(err, DomainError::InvalidInput(_));
        assert!(format!("{}", err).contains("min_stream_count"));
    }

    #[test]
    fn test_criteria_build_after_greater_than_before_rejected() {
        let now = Timestamp::now();
        let err = SessionQueryCriteria::builder()
            .created_after(now)
            .created_before(now - jiff::SignedDuration::from_hours(1))
            .build()
            .unwrap_err();
        assert!(format!("{}", err).contains("created_after"));
    }

    #[test]
    fn test_criteria_build_empty_states_rejected() {
        let err = SessionQueryCriteria::builder()
            .states(vec![])
            .build()
            .unwrap_err();
        assert!(format!("{}", err).contains("empty"));
    }

    #[test]
    fn test_criteria_build_valid_criteria_accepted() {
        let now = Timestamp::now();
        let criteria = SessionQueryCriteria::builder()
            .states(vec![SessionState::Active])
            .created_after(now - jiff::SignedDuration::from_hours(1))
            .created_before(now)
            .min_stream_count(1)
            .max_stream_count(10)
            .build()
            .unwrap();
        assert_eq!(criteria.states(), Some([SessionState::Active].as_slice()));
        assert_eq!(criteria.min_stream_count(), Some(1));
    }

    // Tests for StreamFilter
    #[test]
    fn test_stream_filter_default() {
        let filter = StreamFilter::default();
        assert!(filter.statuses().is_none());
        assert!(filter.created_after().is_none());
        assert!(filter.has_frames().is_none());
    }

    #[test]
    fn test_stream_filter_build_empty_statuses_rejected() {
        let err = StreamFilter::builder()
            .statuses(vec![])
            .build()
            .unwrap_err();
        assert_matches!(err, DomainError::InvalidInput(_));
        assert!(format!("{}", err).contains("empty"));
    }

    #[test]
    fn test_stream_filter_build_keeps_statuses_in_order() {
        let filter = StreamFilter::builder()
            .statuses(vec![StreamState::Streaming, StreamState::Preparing])
            .build()
            .unwrap();
        assert_eq!(
            filter.statuses().unwrap().as_slice(),
            [StreamState::Streaming, StreamState::Preparing]
        );
    }

    #[test]
    fn test_stream_filter_clone() {
        let filter = StreamFilter::builder()
            .has_frames(FramePresence::WithFrames)
            .created_after(Timestamp::now())
            .build()
            .unwrap();
        let cloned = filter.clone();
        assert_eq!(cloned.has_frames(), filter.has_frames());
        assert_eq!(cloned.created_after(), filter.created_after());
    }

    // Tests for StreamTransition
    #[test]
    fn test_stream_transition_fail_keeps_reason() {
        let transition = StreamTransition::Fail {
            reason: "boom".to_string(),
        };
        assert_eq!(transition.clone(), transition);
        assert_ne!(transition, StreamTransition::Cancel);
    }

    // Tests for SessionQueryResult
    #[test]
    fn test_session_query_result() {
        let result = SessionQueryResult {
            sessions: vec![],
            total_count: 100,
            has_more: true,
            query_duration_ms: 50,
            scan_limit_reached: false,
        };
        assert!(result.sessions.is_empty());
        assert_eq!(result.total_count, 100);
        assert!(result.has_more);
        assert_eq!(result.query_duration_ms, 50);
        assert!(!result.scan_limit_reached);
    }

    #[test]
    fn test_session_query_result_debug() {
        let result = SessionQueryResult {
            sessions: vec![],
            total_count: 0,
            has_more: false,
            query_duration_ms: 0,
            scan_limit_reached: false,
        };
        let debug = format!("{:?}", result);
        assert!(debug.contains("SessionQueryResult"));
    }

    #[test]
    fn test_session_query_result_clone() {
        let result = SessionQueryResult {
            sessions: vec![],
            total_count: 25,
            has_more: false,
            query_duration_ms: 10,
            scan_limit_reached: true,
        };
        let cloned = result.clone();
        assert_eq!(cloned.total_count, result.total_count);
        assert_eq!(cloned.has_more, result.has_more);
        assert_eq!(cloned.query_duration_ms, result.query_duration_ms);
        assert_eq!(cloned.scan_limit_reached, result.scan_limit_reached);
    }

    // Tests for SessionHealthSnapshot
    #[test]
    fn test_session_health_snapshot() {
        let mut metrics = HashMap::new();
        metrics.insert("cpu_usage".to_string(), 0.5);
        metrics.insert("memory_usage".to_string(), 0.75);

        let session_id = SessionId::new();
        let snapshot = SessionHealthSnapshot {
            session_id,
            is_healthy: true,
            active_streams: 5,
            total_frames: 1000,
            last_activity: Timestamp::now(),
            error_rate: 0.01,
            metrics,
        };

        assert_eq!(snapshot.session_id, session_id);
        assert!(snapshot.is_healthy);
        assert_eq!(snapshot.active_streams, 5);
        assert_eq!(snapshot.total_frames, 1000);
        assert_eq!(snapshot.error_rate, 0.01);
        assert_eq!(snapshot.metrics.len(), 2);
    }

    #[test]
    fn test_session_health_snapshot_unhealthy() {
        let snapshot = SessionHealthSnapshot {
            session_id: SessionId::new(),
            is_healthy: false,
            active_streams: 0,
            total_frames: 0,
            last_activity: Timestamp::now(),
            error_rate: 0.5,
            metrics: HashMap::new(),
        };
        assert!(!snapshot.is_healthy);
        assert_eq!(snapshot.error_rate, 0.5);
    }

    #[test]
    fn test_session_health_snapshot_clone() {
        let mut metrics = HashMap::new();
        metrics.insert("test".to_string(), 1.0);
        let snapshot = SessionHealthSnapshot {
            session_id: SessionId::new(),
            is_healthy: true,
            active_streams: 3,
            total_frames: 500,
            last_activity: Timestamp::now(),
            error_rate: 0.0,
            metrics,
        };
        let cloned = snapshot.clone();
        assert_eq!(cloned.session_id, snapshot.session_id);
        assert_eq!(cloned.is_healthy, snapshot.is_healthy);
        assert_eq!(cloned.active_streams, snapshot.active_streams);
    }

    // Tests for StreamStatistics
    #[test]
    fn test_stream_statistics() {
        let stats = StreamStatistics {
            total_frames: 100,
            total_bytes: 1024 * 1024,
            priority_distribution: PriorityDistribution::default(),
            avg_frame_size: 10240.0,
            creation_time: Timestamp::now(),
            completion_time: Some(Timestamp::now()),
            processing_duration: Some(Duration::from_secs(60)),
        };
        assert_eq!(stats.total_frames, 100);
        assert_eq!(stats.total_bytes, 1024 * 1024);
        assert_eq!(stats.avg_frame_size, 10240.0);
        assert!(stats.completion_time.is_some());
        assert!(stats.processing_duration.is_some());
    }

    #[test]
    fn test_stream_statistics_in_progress() {
        let stats = StreamStatistics {
            total_frames: 50,
            total_bytes: 512 * 1024,
            priority_distribution: PriorityDistribution::default(),
            avg_frame_size: 10485.76,
            creation_time: Timestamp::now(),
            completion_time: None,
            processing_duration: None,
        };
        assert!(stats.completion_time.is_none());
        assert!(stats.processing_duration.is_none());
    }

    #[test]
    fn test_stream_statistics_clone() {
        let stats = StreamStatistics {
            total_frames: 25,
            total_bytes: 256 * 1024,
            priority_distribution: PriorityDistribution::default(),
            avg_frame_size: 10485.76,
            creation_time: Timestamp::now(),
            completion_time: None,
            processing_duration: None,
        };
        let cloned = stats.clone();
        assert_eq!(cloned.total_frames, stats.total_frames);
        assert_eq!(cloned.total_bytes, stats.total_bytes);
        assert_eq!(cloned.avg_frame_size, stats.avg_frame_size);
    }

    #[test]
    fn matches_applies_every_rule() {
        use crate::domain::aggregates::{ClientInfo, stream_session::SessionConfig};
        use crate::domain::value_objects::JsonData;

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        session.create_stream(JsonData::Null).unwrap();
        session.set_client(ClientInfo {
            label: Some("Test Client".into()),
            ..ClientInfo::default()
        });
        let created = session.created_at();
        let second = jiff::SignedDuration::from_secs(1);
        let matches = |build: fn(SessionQueryCriteriaBuilder) -> SessionQueryCriteriaBuilder| {
            build(SessionQueryCriteria::builder())
                .build()
                .unwrap()
                .matches(&session)
        };
        let at =
            |criteria: SessionQueryCriteriaBuilder| criteria.build().unwrap().matches(&session);

        assert!(matches(|c| c));
        assert!(matches(|c| c.states(vec![SessionState::Active])));
        assert!(!matches(|c| c.states(vec![SessionState::Expired])));
        assert!(matches(|c| c.exclude_expired(true)));
        assert!(at(
            SessionQueryCriteria::builder().created_after(created - second)
        ));
        assert!(!at(
            SessionQueryCriteria::builder().created_after(created + second)
        ));
        assert!(at(
            SessionQueryCriteria::builder().created_before(created + second)
        ));
        assert!(!at(
            SessionQueryCriteria::builder().created_before(created - second)
        ));
        assert!(matches(|c| c.has_active_streams(true)));
        assert!(!matches(|c| c.has_active_streams(false)));
        assert!(matches(|c| c.min_stream_count(1).max_stream_count(1)));
        assert!(!matches(|c| c.min_stream_count(2)));
        assert!(!matches(|c| c.max_stream_count(0)));
        assert!(matches(|c| c.client_info_pattern("test".to_string())));
        assert!(!matches(|c| c.client_info_pattern("other".to_string())));
    }
}
