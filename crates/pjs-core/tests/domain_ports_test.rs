//! Tests for domain ports (trait definitions and supporting types)
//!
//! These tests ensure that the port interfaces are well-defined and
//! that supporting types behave correctly.

use pjson_rs::domain::ports::{
    FramePresence, SessionPagination, SessionQueryCriteria, SessionQueryResult, SessionSortField,
    SortOrder, StreamFilter, StreamStatistics, StreamStatus, SystemTimeProvider, TimeProvider,
};
use std::time::Duration;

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
    let criteria = SessionQueryCriteria::builder()
        .exclude_expired(false)
        .build()
        .unwrap();

    assert!(criteria.states().is_none());
    assert!(criteria.created_after().is_none());
}

#[test]
fn test_session_query_criteria_with_filters() {
    let now = jiff::Timestamp::now();

    let criteria = SessionQueryCriteria::builder()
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
    let criteria = SessionQueryCriteria::builder()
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

// StreamFilter tests

#[test]
fn test_stream_filter_empty() {
    let filter = StreamFilter::builder().build().unwrap();

    assert!(filter.statuses().is_none());
    assert!(filter.created_after().is_none());
}

#[test]
fn test_stream_filter_with_criteria() {
    let filter = StreamFilter::builder()
        .statuses(vec![StreamStatus::Active, StreamStatus::Completed])
        .created_after(jiff::Timestamp::now())
        .has_frames(FramePresence::WithFrames)
        .build()
        .unwrap();

    assert_eq!(filter.statuses().unwrap().as_slice().len(), 2);
    assert!(filter.created_after().is_some());
    assert_eq!(filter.has_frames(), Some(FramePresence::WithFrames));
}

#[test]
fn test_stream_filter_clone() {
    let filter = StreamFilter::builder()
        .statuses(vec![StreamStatus::Active])
        .has_frames(FramePresence::WithoutFrames)
        .build()
        .unwrap();

    let cloned = filter.clone();
    assert_eq!(cloned.statuses().unwrap().as_slice().len(), 1);
    assert_eq!(cloned.has_frames(), Some(FramePresence::WithoutFrames));
}

// StreamStatus tests

#[test]
fn test_stream_status_variants() {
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

#[test]
fn test_stream_status_equality() {
    assert_eq!(StreamStatus::Active, StreamStatus::Active);
    assert_ne!(StreamStatus::Active, StreamStatus::Paused);
}

#[test]
fn test_stream_status_clone() {
    let status = StreamStatus::Active;
    let cloned = status.clone();
    assert_eq!(status, cloned);
}

#[test]
fn test_stream_status_debug() {
    let status = StreamStatus::Completed;
    let debug_str = format!("{:?}", status);
    assert!(debug_str.contains("Completed"));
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

// StreamStatistics tests

#[test]
fn test_stream_statistics_creation() {
    let now = jiff::Timestamp::now();

    let stats = StreamStatistics {
        total_frames: 100,
        total_bytes: 1024 * 1024,
        priority_distribution: pjson_rs::domain::events::PriorityDistribution::default(),
        avg_frame_size: 10240.0,
        creation_time: now,
        completion_time: Some(now + jiff::SignedDuration::from_secs(60)),
        processing_duration: Some(Duration::from_secs(60)),
    };

    assert_eq!(stats.total_frames, 100);
    assert_eq!(stats.total_bytes, 1024 * 1024);
    assert_eq!(stats.avg_frame_size, 10240.0);
    assert!(stats.completion_time.is_some());
}

#[test]
fn test_stream_statistics_clone() {
    let now = jiff::Timestamp::now();

    let stats = StreamStatistics {
        total_frames: 50,
        total_bytes: 512 * 1024,
        priority_distribution: pjson_rs::domain::events::PriorityDistribution::default(),
        avg_frame_size: 10240.0,
        creation_time: now,
        completion_time: None,
        processing_duration: None,
    };

    let cloned = stats.clone();
    assert_eq!(cloned.total_frames, 50);
    assert!(cloned.completion_time.is_none());
}

#[test]
fn test_stream_statistics_debug() {
    let now = jiff::Timestamp::now();

    let stats = StreamStatistics {
        total_frames: 10,
        total_bytes: 1024,
        priority_distribution: pjson_rs::domain::events::PriorityDistribution::default(),
        avg_frame_size: 102.4,
        creation_time: now,
        completion_time: None,
        processing_duration: None,
    };

    let debug_str = format!("{:?}", stats);
    assert!(debug_str.contains("StreamStatistics"));
}
