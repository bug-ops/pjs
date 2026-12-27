//! Comprehensive tests for GAT-based memory repositories
//!
//! Coverage targets:
//! - CRUD operations for sessions
//! - CRUD operations for streams
//! - Query operations
//! - Concurrent access patterns
//! - Repository helper methods

use pjson_rs::domain::events::SessionState;
use pjson_rs::domain::ports::{
    EvictedSession, OwnerFilter, SessionPagination, SessionQueryCriteria,
};
use pjson_rs::{
    domain::{
        aggregates::{StreamSession, stream_session::SessionConfig},
        ports::StreamRepositoryGat,
        value_objects::{JsonData, SessionId},
    },
    infrastructure::adapters::gat_memory_repository::GatInMemoryStreamRepository,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

// ============================================================================
// StreamRepository Tests - Creation
// ============================================================================

#[test]
fn test_repository_new_empty() {
    let repo = GatInMemoryStreamRepository::new();

    assert_eq!(repo.session_count(), 0);
}

#[test]
fn test_repository_default_empty() {
    let repo = GatInMemoryStreamRepository::default();

    assert_eq!(repo.session_count(), 0);
}

#[test]
fn test_repository_clone() {
    let repo1 = GatInMemoryStreamRepository::new();
    let repo2 = repo1.clone();

    // Clones share the same underlying storage
    assert_eq!(repo1.session_count(), repo2.session_count());
}

// ============================================================================
// StreamRepository Tests - CRUD Operations
// ============================================================================

#[tokio::test]
async fn test_save_and_find_session() {
    let repo = GatInMemoryStreamRepository::new();
    let session = StreamSession::new(SessionConfig::default());
    let session_id = session.id();

    repo.save_session(session.clone()).await.unwrap();

    let found = repo.find_session(session_id).await.unwrap();

    assert!(found.is_some());
    assert_eq!(found.unwrap().id(), session_id);
}

#[tokio::test]
async fn test_find_nonexistent_session() {
    let repo = GatInMemoryStreamRepository::new();
    let fake_id = SessionId::new();

    let result = repo.find_session(fake_id).await.unwrap();

    assert!(result.is_none());
}

#[tokio::test]
async fn test_save_multiple_sessions() {
    let repo = GatInMemoryStreamRepository::new();

    let session1 = StreamSession::new(SessionConfig::default());
    let session2 = StreamSession::new(SessionConfig::default());
    let session3 = StreamSession::new(SessionConfig::default());

    repo.save_session(session1.clone()).await.unwrap();
    repo.save_session(session2.clone()).await.unwrap();
    repo.save_session(session3.clone()).await.unwrap();

    assert_eq!(repo.session_count(), 3);

    let found1 = repo.find_session(session1.id()).await.unwrap();
    let found2 = repo.find_session(session2.id()).await.unwrap();
    let found3 = repo.find_session(session3.id()).await.unwrap();

    assert!(found1.is_some());
    assert!(found2.is_some());
    assert!(found3.is_some());
}

#[tokio::test]
async fn test_save_overwrites_existing_session() {
    let repo = GatInMemoryStreamRepository::new();
    let mut session = StreamSession::new(SessionConfig::default());
    let session_id = session.id();

    repo.save_session(session.clone()).await.unwrap();
    assert_eq!(repo.session_count(), 1);

    // Activate and save again
    session.activate().unwrap();
    repo.save_session(session.clone()).await.unwrap();

    assert_eq!(repo.session_count(), 1); // Still 1 session

    let found = repo.find_session(session_id).await.unwrap().unwrap();
    assert!(found.is_active()); // Should have updated state
}

#[tokio::test]
async fn test_evict_removes_ended_sessions_and_reports_their_streams() {
    let repo = GatInMemoryStreamRepository::new();
    let mut ended = StreamSession::new(SessionConfig::default());
    ended.activate().unwrap();
    let stream_id = ended.create_stream(JsonData::Null).unwrap();
    ended.close().unwrap();
    let ended_id = ended.id();
    let mut live = StreamSession::new(SessionConfig::default());
    live.activate().unwrap();
    let live_id = live.id();
    repo.save_session(ended).await.unwrap();
    repo.save_session(live).await.unwrap();

    let within_grace = repo
        .evict_ended_sessions(Duration::from_mins(5))
        .await
        .unwrap();
    let evicted = repo.evict_ended_sessions(Duration::ZERO).await.unwrap();

    assert!(within_grace.is_empty());
    assert_eq!(
        evicted,
        [EvictedSession {
            session_id: ended_id,
            stream_ids: vec![stream_id],
        }]
    );
    assert!(repo.find_session(ended_id).await.unwrap().is_none());
    assert!(repo.find_session(live_id).await.unwrap().is_some());
}

#[tokio::test]
async fn test_clear_all_sessions() {
    let repo = GatInMemoryStreamRepository::new();

    for _ in 0..5 {
        let session = StreamSession::new(SessionConfig::default());
        repo.save_session(session).await.unwrap();
    }

    assert_eq!(repo.session_count(), 5);

    repo.clear();

    assert_eq!(repo.session_count(), 0);
}

// ============================================================================
// StreamRepository Tests - Query Operations
// ============================================================================

#[tokio::test]
async fn test_find_sessions_empty() {
    let repo = GatInMemoryStreamRepository::new();

    let active = repo
        .find_sessions_by_criteria(
            SessionQueryCriteria::new(OwnerFilter::Any),
            SessionPagination::default(),
        )
        .await
        .unwrap()
        .sessions;

    assert_eq!(active.len(), 0);
}

#[tokio::test]
async fn test_find_sessions_filters_inactive() {
    let repo = GatInMemoryStreamRepository::new();

    let session1 = StreamSession::new(SessionConfig::default());
    let mut session2 = StreamSession::new(SessionConfig::default());
    let mut session3 = StreamSession::new(SessionConfig::default());

    session2.activate().unwrap();
    session3.activate().unwrap();

    repo.save_session(session1).await.unwrap();
    repo.save_session(session2).await.unwrap();
    repo.save_session(session3).await.unwrap();

    let active = repo
        .find_sessions_by_criteria(
            SessionQueryCriteria::builder(OwnerFilter::Any)
                .states(vec![SessionState::Active])
                .build()
                .unwrap(),
            SessionPagination::default(),
        )
        .await
        .unwrap()
        .sessions;

    assert_eq!(active.len(), 2); // Only activated sessions
}

#[tokio::test]
async fn test_find_sessions_all_active() {
    let repo = GatInMemoryStreamRepository::new();

    for _ in 0..5 {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        repo.save_session(session).await.unwrap();
    }

    let active = repo
        .find_sessions_by_criteria(
            SessionQueryCriteria::new(OwnerFilter::Any),
            SessionPagination::default(),
        )
        .await
        .unwrap()
        .sessions;

    assert_eq!(active.len(), 5);
}

#[tokio::test]
async fn test_all_session_ids() {
    let repo = GatInMemoryStreamRepository::new();

    let session1 = StreamSession::new(SessionConfig::default());
    let session2 = StreamSession::new(SessionConfig::default());

    let id1 = session1.id();
    let id2 = session2.id();

    repo.save_session(session1).await.unwrap();
    repo.save_session(session2).await.unwrap();

    let all_ids = repo.all_session_ids();

    assert_eq!(all_ids.len(), 2);
    assert!(all_ids.contains(&id1));
    assert!(all_ids.contains(&id2));
}

#[tokio::test]
async fn test_all_session_ids_empty() {
    let repo = GatInMemoryStreamRepository::new();

    let all_ids = repo.all_session_ids();

    assert_eq!(all_ids.len(), 0);
}

// ============================================================================
// StreamRepository Tests - Concurrent Access
// ============================================================================

#[tokio::test]
async fn test_concurrent_saves() {
    let repo = Arc::new(GatInMemoryStreamRepository::new());
    let mut tasks = JoinSet::new();

    for _ in 0..10 {
        let repo_clone = Arc::clone(&repo);
        tasks.spawn(async move {
            let session = StreamSession::new(SessionConfig::default());
            repo_clone.save_session(session).await.unwrap();
        });
    }

    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }

    assert_eq!(repo.session_count(), 10);
}

#[tokio::test]
async fn test_concurrent_reads() {
    let repo = Arc::new(GatInMemoryStreamRepository::new());
    let session = StreamSession::new(SessionConfig::default());
    let session_id = session.id();

    repo.save_session(session).await.unwrap();

    let mut tasks = JoinSet::new();

    for _ in 0..10 {
        let repo_clone = Arc::clone(&repo);
        let id = session_id;
        tasks.spawn(async move {
            let found = repo_clone.find_session(id).await.unwrap();
            assert!(found.is_some());
        });
    }

    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
}

#[tokio::test]
async fn test_concurrent_mixed_operations() {
    let repo = Arc::new(GatInMemoryStreamRepository::new());
    let mut tasks = JoinSet::new();

    // Create some initial sessions
    for _ in 0..5 {
        let session = StreamSession::new(SessionConfig::default());
        repo.save_session(session).await.unwrap();
    }

    // Mix of operations
    for i in 0..20 {
        let repo_clone = Arc::clone(&repo);
        if i % 3 == 0 {
            // Save
            tasks.spawn(async move {
                let session = StreamSession::new(SessionConfig::default());
                repo_clone.save_session(session).await.unwrap();
            });
        } else if i % 3 == 1 {
            // Read
            tasks.spawn(async move {
                let _ = repo_clone
                    .find_sessions_by_criteria(
                        SessionQueryCriteria::new(OwnerFilter::Any),
                        SessionPagination::default(),
                    )
                    .await;
            });
        } else {
            // Count
            tasks.spawn(async move {
                let _ = repo_clone.session_count();
            });
        }
    }

    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }

    // Should have initial 5 + ~7 new saves = ~12 sessions
    assert!(repo.session_count() >= 5);
}
