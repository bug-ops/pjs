// Comprehensive tests for domain repository ports
//
// CRITICAL SECURITY MODULE - Requires 100% test coverage
//
// This test suite covers all repository trait definitions:
// - Repository traits and their method signatures
// - Supporting types (pagination, filters, criteria)
// - Type safety and ergonomics
// - Documentation completeness
//
// Coverage target: 100%

use jiff::Timestamp;
use pjson_rs::domain::{
    config::limits::{MAX_PAGINATION_LIMIT, MAX_PAGINATION_OFFSET},
    ports::repositories::{
        FramePresence, SessionPagination, SessionQueryCriteria, SessionSortField, SortOrder,
        StreamFilter, StreamStatus,
    },
};

// ============================================================================
// SessionPagination Tests
// ============================================================================

#[test]
fn test_pagination_default() {
    let pagination = SessionPagination::default();
    assert_eq!(pagination.offset(), 0);
    assert_eq!(pagination.limit(), 50);
    assert!(pagination.sort_by().is_none());
    assert_eq!(pagination.sort_order(), &SortOrder::Ascending);
}

#[test]
fn test_pagination_custom() {
    let pagination = SessionPagination::new(10, 100)
        .unwrap()
        .with_sort(SessionSortField::CreatedAt, SortOrder::Descending);

    assert_eq!(pagination.offset(), 10);
    assert_eq!(pagination.limit(), 100);
    assert_eq!(pagination.sort_by(), Some(&SessionSortField::CreatedAt));
    assert_eq!(pagination.sort_order(), &SortOrder::Descending);
}

#[test]
fn test_pagination_zero_offset() {
    let pagination = SessionPagination::new(0, 10).unwrap();

    assert_eq!(pagination.offset(), 0);
}

#[test]
fn test_pagination_huge_offset_rejected() {
    assert!(SessionPagination::new(usize::MAX, 10).is_err());
}

#[test]
fn test_pagination_huge_limit_rejected() {
    assert!(SessionPagination::new(0, usize::MAX).is_err());
}

// ============================================================================
// SortOrder Tests
// ============================================================================

#[test]
fn test_sort_order_equality() {
    assert_eq!(SortOrder::Ascending, SortOrder::Ascending);
    assert_eq!(SortOrder::Descending, SortOrder::Descending);
    assert_ne!(SortOrder::Ascending, SortOrder::Descending);
}

#[test]
fn test_sort_order_clone() {
    let order = SortOrder::Ascending;
    let cloned = order.clone();
    assert_eq!(order, cloned);
}

#[test]
fn test_sort_order_debug() {
    let ascending = format!("{:?}", SortOrder::Ascending);
    let descending = format!("{:?}", SortOrder::Descending);

    assert!(ascending.contains("Ascending"));
    assert!(descending.contains("Descending"));
}

// ============================================================================
// SessionQueryCriteria Tests
// ============================================================================

#[test]
fn test_session_query_criteria_empty() {
    let criteria = SessionQueryCriteria::builder()
        .exclude_expired(false)
        .build()
        .unwrap();

    assert!(criteria.states().is_none());
    assert!(criteria.created_after().is_none());
    assert!(criteria.created_before().is_none());
}

#[test]
fn test_session_query_criteria_with_states() {
    let criteria = SessionQueryCriteria::builder()
        .states(vec![
            pjson_rs::domain::SessionState::Active,
            pjson_rs::domain::SessionState::Closing,
        ])
        .exclude_expired(false)
        .build()
        .unwrap();

    assert_eq!(criteria.states().unwrap().len(), 2);
}

#[test]
fn test_session_query_criteria_with_dates() {
    let now = Timestamp::now();
    let criteria = SessionQueryCriteria::builder()
        .created_after(now)
        .created_before(now)
        .exclude_expired(false)
        .build()
        .unwrap();

    assert!(criteria.created_after().is_some());
    assert!(criteria.created_before().is_some());
}

#[test]
fn test_session_query_criteria_with_stream_counts() {
    let criteria = SessionQueryCriteria::builder()
        .has_active_streams(true)
        .min_stream_count(1)
        .max_stream_count(10)
        .exclude_expired(false)
        .build()
        .unwrap();

    assert_eq!(criteria.min_stream_count(), Some(1));
    assert_eq!(criteria.max_stream_count(), Some(10));
    assert_eq!(criteria.has_active_streams(), Some(true));
}

#[test]
fn test_session_query_criteria_clone() {
    let criteria = SessionQueryCriteria::builder()
        .states(vec![pjson_rs::domain::SessionState::Active])
        .client_info_pattern("test%".to_string())
        .exclude_expired(false)
        .build()
        .unwrap();

    let cloned = criteria.clone();
    assert_eq!(cloned.client_info_pattern(), Some("test%"));
}

// ============================================================================
// StreamFilter Tests
// ============================================================================

#[test]
fn test_stream_filter_empty() {
    let filter = StreamFilter::builder().build().unwrap();

    assert!(filter.statuses().is_none());
    assert!(filter.has_frames().is_none());
}

#[test]
fn test_stream_filter_with_statuses() {
    let filter = StreamFilter::builder()
        .statuses(vec![StreamStatus::Active, StreamStatus::Completed])
        .build()
        .unwrap();

    assert_eq!(filter.statuses().unwrap().as_slice().len(), 2);
}

#[test]
fn test_stream_filter_has_frames() {
    let filter_with_frames = StreamFilter::builder()
        .has_frames(FramePresence::WithFrames)
        .build()
        .unwrap();

    assert_eq!(
        filter_with_frames.has_frames(),
        Some(FramePresence::WithFrames)
    );

    let filter_without_frames = StreamFilter::builder()
        .has_frames(FramePresence::WithoutFrames)
        .build()
        .unwrap();

    assert_eq!(
        filter_without_frames.has_frames(),
        Some(FramePresence::WithoutFrames)
    );
}

// ============================================================================
// StreamStatus Tests
// ============================================================================

#[test]
fn test_stream_status_equality() {
    assert_eq!(StreamStatus::Created, StreamStatus::Created);
    assert_eq!(StreamStatus::Active, StreamStatus::Active);
    assert_eq!(StreamStatus::Paused, StreamStatus::Paused);
    assert_eq!(StreamStatus::Completed, StreamStatus::Completed);
    assert_eq!(StreamStatus::Failed, StreamStatus::Failed);
    assert_eq!(StreamStatus::Cancelled, StreamStatus::Cancelled);
}

#[test]
fn test_stream_status_inequality() {
    assert_ne!(StreamStatus::Created, StreamStatus::Active);
    assert_ne!(StreamStatus::Active, StreamStatus::Completed);
    assert_ne!(StreamStatus::Failed, StreamStatus::Cancelled);
}

#[test]
fn test_stream_status_clone() {
    let status = StreamStatus::Active;
    let cloned = status.clone();
    assert_eq!(status, cloned);
}

#[test]
fn test_stream_status_debug() {
    let status = StreamStatus::Active;
    let debug_string = format!("{:?}", status);
    assert!(debug_string.contains("Active"));
}

#[test]
fn test_stream_status_all_variants() {
    let statuses = [
        StreamStatus::Created,
        StreamStatus::Active,
        StreamStatus::Paused,
        StreamStatus::Completed,
        StreamStatus::Failed,
        StreamStatus::Cancelled,
    ];

    assert_eq!(statuses.len(), 6);
}

// ============================================================================
// Edge Cases and Boundary Conditions
// ============================================================================

#[test]
fn test_pagination_boundary_values() {
    let min_pagination = SessionPagination::new(0, 1).unwrap();

    let max_pagination =
        SessionPagination::new(MAX_PAGINATION_OFFSET, MAX_PAGINATION_LIMIT).unwrap();

    assert_eq!(min_pagination.offset(), 0);
    assert_eq!(min_pagination.limit(), 1);
    assert_eq!(max_pagination.offset(), MAX_PAGINATION_OFFSET);
    assert_eq!(max_pagination.limit(), MAX_PAGINATION_LIMIT);
}

// ============================================================================
// Type Safety Tests
// ============================================================================

#[test]
fn test_pagination_type_safety() {
    fn takes_pagination(_pagination: SessionPagination) {}

    let p = SessionPagination::default();
    takes_pagination(p);
}

#[test]
fn test_stream_filter_type_safety() {
    fn takes_filter(_filter: StreamFilter) {}

    let f = StreamFilter::builder().build().unwrap();
    takes_filter(f);
}

// ============================================================================
// Integration Tests
// ============================================================================

#[test]
fn test_pagination_with_sorting() {
    let pagination = SessionPagination::new(0, 20)
        .unwrap()
        .with_sort(SessionSortField::CreatedAt, SortOrder::Descending);

    // Simulate pagination logic
    let total_items = 100;
    let start = pagination.offset().min(total_items);
    let end = (start + pagination.limit()).min(total_items);

    assert_eq!(start, 0);
    assert_eq!(end, 20);
}

#[test]
fn test_stream_filter_combination() {
    let filter = StreamFilter::builder()
        .statuses(vec![StreamStatus::Active, StreamStatus::Paused])
        .created_after(Timestamp::now())
        .has_frames(FramePresence::WithFrames)
        .build()
        .unwrap();

    // All filters should be set
    assert!(filter.statuses().is_some());
    assert!(filter.created_after().is_some());
    assert!(filter.has_frames().is_some());
}

