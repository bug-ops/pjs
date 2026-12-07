//! Tests for domain ports (trait definitions and supporting types)
//!
//! These tests ensure that the port interfaces are well-defined and
//! that supporting types behave correctly.

use pjson_rs::domain::ports::OwnerFilter;
use pjson_rs::domain::ports::{
    SessionPagination, SessionQueryCriteria, SessionQueryResult, SessionSortField, SortOrder,
    SystemTimeProvider, TimeProvider,
};

// TimeProvider tests

#[test]
fn test_system_time_provider_now() {
    let provider = SystemTimeProvider;
    let now = provider.now();

    // Verify time is recent (within last minute)
    let diff = jiff::Timestamp::now() - now;
    assert!(diff.as_secs().abs() < 60);
}

#[test]
fn test_system_time_provider_now_millis() {
    let provider = SystemTimeProvider;
    let millis = provider.now_millis();

    // Verify timestamp is reasonable (after 2020)
    assert!(millis > 1577836800000); // Jan 1, 2020
}

#[test]
fn test_system_time_provider_clone() {
    let provider = SystemTimeProvider;
    let provider2 = provider.clone();

    let time1 = provider.now_millis();
    let time2 = provider2.now_millis();

    // Times should be very close
    assert!((time1 as i64 - time2 as i64).abs() < 1000);
}

#[test]
fn test_system_time_provider_debug() {
    let provider = SystemTimeProvider;
    let debug_str = format!("{:?}", provider);
    assert!(debug_str.contains("SystemTimeProvider"));
}

// SessionPagination tests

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
    let pagination = SessionPagination::new(100, 20)
        .unwrap()
        .with_sort(SessionSortField::CreatedAt, SortOrder::Descending);

    assert_eq!(pagination.offset(), 100);
    assert_eq!(pagination.limit(), 20);
    assert_eq!(
        pagination.sort_by().copied().unwrap(),
        SessionSortField::CreatedAt
    );
    assert_eq!(pagination.sort_order(), &SortOrder::Descending);
}

#[test]
fn test_pagination_clone() {
    let pagination = SessionPagination::new(50, 25)
        .unwrap()
        .with_sort(SessionSortField::UpdatedAt, SortOrder::Ascending);

    let cloned = pagination.clone();
    assert_eq!(cloned.offset(), 50);
    assert_eq!(cloned.limit(), 25);
}

#[test]
fn test_pagination_debug() {
    let pagination = SessionPagination::default();
    let debug_str = format!("{:?}", pagination);
    assert!(debug_str.contains("Pagination"));
}

// SortOrder tests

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
    let ascending = SortOrder::Ascending;
    let descending = SortOrder::Descending;

    assert!(format!("{:?}", ascending).contains("Ascending"));
    assert!(format!("{:?}", descending).contains("Descending"));
}

// SessionQueryCriteria tests

#[test]
fn test_session_query_criteria_default() {
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
        .exclude_expired(false)
        .build()
        .unwrap();

    assert!(criteria.states().is_none());
    assert!(criteria.created_after().is_none());
}

#[test]
fn test_session_query_criteria_with_filters() {
    let now = jiff::Timestamp::now();

    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
        .states(vec![
            pjson_rs::domain::SessionState::Active,
            pjson_rs::domain::SessionState::Initializing,
        ])
        .created_after(now)
        .created_before(now + jiff::SignedDuration::from_hours(1))
        .client_info_pattern("test-*".to_string())
        .has_active_streams(true)
        .min_stream_count(1)
        .max_stream_count(10)
        .exclude_expired(false)
        .build()
        .unwrap();

    assert_eq!(criteria.states().unwrap().len(), 2);
    assert!(criteria.created_after().is_some());
    assert_eq!(criteria.client_info_pattern().unwrap(), "test-*");
}

#[test]
fn test_session_query_criteria_clone() {
    let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
        .states(vec![pjson_rs::domain::SessionState::Active])
        .client_info_pattern("pattern".to_string())
        .has_active_streams(true)
        .min_stream_count(5)
        .max_stream_count(20)
        .exclude_expired(false)
        .build()
        .unwrap();

    let cloned = criteria.clone();
    assert_eq!(cloned.states().unwrap().len(), 1);
    assert_eq!(cloned.min_stream_count(), Some(5));
}

// SessionQueryResult tests

#[test]
fn test_session_query_result_empty() {
    let result = SessionQueryResult {
        sessions: vec![],
        total_count: 0,
        has_more: false,
        query_duration_ms: 10,
        scan_limit_reached: false,
    };

    assert_eq!(result.sessions.len(), 0);
    assert_eq!(result.total_count, 0);
    assert!(!result.has_more);
}

#[test]
fn test_session_query_result_clone() {
    let result = SessionQueryResult {
        sessions: vec![],
        total_count: 100,
        has_more: true,
        query_duration_ms: 50,
        scan_limit_reached: false,
    };

    let cloned = result.clone();
    assert_eq!(cloned.total_count, 100);
    assert!(cloned.has_more);
}

#[test]
fn test_session_query_result_debug() {
    let result = SessionQueryResult {
        sessions: vec![],
        total_count: 0,
        has_more: false,
        query_duration_ms: 10,
        scan_limit_reached: false,
    };

    let debug_str = format!("{:?}", result);
    assert!(debug_str.contains("SessionQueryResult"));
}
