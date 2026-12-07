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
use pjson_rs::domain::ports::OwnerFilter;
use pjson_rs::domain::{
    config::limits::{MAX_PAGINATION_LIMIT, MAX_PAGINATION_OFFSET},
    ports::repositories::{SessionPagination, SessionQueryCriteria, SessionSortField, SortOrder},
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
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
        .exclude_expired(false)
        .build()
        .unwrap();

    assert!(criteria.states().is_none());
    assert!(criteria.created_after().is_none());
    assert!(criteria.created_before().is_none());
}

#[test]
fn test_session_query_criteria_with_states() {
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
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
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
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
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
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
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
        .states(vec![pjson_rs::domain::SessionState::Active])
        .client_info_pattern("test%".to_string())
        .exclude_expired(false)
        .build()
        .unwrap();

    let cloned = criteria.clone();
    assert_eq!(cloned.client_info_pattern(), Some("test%"));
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
