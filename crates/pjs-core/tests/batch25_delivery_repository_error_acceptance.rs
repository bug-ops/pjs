//! Acceptance test for critic finding M13 (#889): a generic repository error from
//! `complete_stream_delivery_atomic` has an unknown outcome, so the stored
//! frames are not deleted and the claim is not abandoned.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::num::NonZeroUsize;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use axum::http::StatusCode;
use batch25_support::{call, started_stream};
use pjson_rs::domain::{
    DomainError, DomainEvent, DomainResult, SessionState, StreamSession,
    aggregates::delivery::{CompleteRejected, DeliveryEpoch, StreamDelivery},
    entities::{Frame, SourceDocument, stream::StreamConfig},
    ports::{
        EvictedSession, FrameStoreGat, NoopDictionaryStore, OwnerFilter, SessionPagination,
        SessionQueryCriteria, SessionQueryResult, StreamRepositoryGat, SystemTotals,
        gat::FrameStorePage,
    },
    principal::Principal,
    value_objects::{Priority, SessionId, StreamId},
};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use serde_json::json;

#[derive(Default)]
struct LostCommitRepository {
    inner: GatInMemoryStreamRepository,
    abandons: AtomicUsize,
}

impl StreamRepositoryGat for LostCommitRepository {
    async fn find_session(&self, id: SessionId) -> DomainResult<Option<StreamSession>> {
        self.inner.find_session(id).await
    }
    async fn session_owner(&self, id: SessionId) -> DomainResult<Option<Principal>> {
        self.inner.session_owner(id).await
    }
    async fn session_state(&self, id: SessionId) -> DomainResult<Option<SessionState>> {
        self.inner.session_state(id).await
    }
    async fn session_stream_ids(&self, id: SessionId) -> DomainResult<Vec<StreamId>> {
        self.inner.session_stream_ids(id).await
    }
    async fn read_session<T: Send>(
        &self,
        id: SessionId,
        read: impl FnOnce(&StreamSession) -> T + Send,
    ) -> DomainResult<Option<T>> {
        self.inner.read_session(id, read).await
    }
    async fn save_session(&self, session: StreamSession) -> DomainResult<()> {
        self.inner.save_session(session).await
    }
    async fn create_stream_atomic(
        &self,
        id: SessionId,
        data: SourceDocument,
        config: Option<StreamConfig>,
    ) -> DomainResult<(StreamId, Vec<DomainEvent>)> {
        self.inner.create_stream_atomic(id, data, config).await
    }
    async fn start_stream_atomic(
        &self,
        id: SessionId,
        stream: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        self.inner.start_stream_atomic(id, stream).await
    }
    async fn cancel_stream_atomic(
        &self,
        id: SessionId,
        stream: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        self.inner.cancel_stream_atomic(id, stream).await
    }
    async fn begin_stream_delivery_atomic(
        &self,
        id: SessionId,
        stream: StreamId,
        threshold: Priority,
        max_frames: NonZeroUsize,
    ) -> DomainResult<StreamDelivery> {
        self.inner
            .begin_stream_delivery_atomic(id, stream, threshold, max_frames)
            .await
    }
    async fn complete_stream_delivery_atomic(
        &self,
        _: SessionId,
        _: StreamDelivery,
    ) -> DomainResult<Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>> {
        Err(DomainError::InvariantViolation(
            "commit outcome unknown".into(),
        ))
    }
    async fn abandon_stream_delivery_atomic(
        &self,
        id: SessionId,
        stream: StreamId,
        epoch: DeliveryEpoch,
    ) -> DomainResult<()> {
        self.abandons.fetch_add(1, Ordering::SeqCst);
        self.inner
            .abandon_stream_delivery_atomic(id, stream, epoch)
            .await
    }
    async fn stream_exists(&self, id: SessionId, stream: StreamId) -> DomainResult<bool> {
        self.inner.stream_exists(id, stream).await
    }
    async fn close_session_atomic(&self, id: SessionId) -> DomainResult<Vec<DomainEvent>> {
        self.inner.close_session_atomic(id).await
    }
    async fn evict_ended_sessions(&self, grace: Duration) -> DomainResult<Vec<EvictedSession>> {
        self.inner.evict_ended_sessions(grace).await
    }
    async fn aggregate_stats(&self, owner: OwnerFilter) -> DomainResult<SystemTotals> {
        self.inner.aggregate_stats(owner).await
    }
    async fn find_sessions_by_criteria(
        &self,
        criteria: SessionQueryCriteria,
        pagination: SessionPagination,
    ) -> DomainResult<SessionQueryResult> {
        self.inner
            .find_sessions_by_criteria(criteria, pagination)
            .await
    }
    async fn session_exists(&self, id: SessionId) -> DomainResult<bool> {
        self.inner.session_exists(id).await
    }
}

#[derive(Default)]
struct CountingFrameStore {
    inner: InMemoryFrameStore,
    deletes: AtomicUsize,
    stream: Mutex<Option<StreamId>>,
}

impl FrameStoreGat for CountingFrameStore {
    async fn append_frames(&self, stream: StreamId, frames: Vec<Frame>) -> DomainResult<()> {
        *self.stream.lock().expect("lock") = Some(stream);
        self.inner.append_frames(stream, frames).await
    }
    async fn get_frames(
        &self,
        stream: StreamId,
        since: Option<u64>,
        priority: Option<Priority>,
        limit: Option<usize>,
    ) -> DomainResult<FrameStorePage> {
        self.inner.get_frames(stream, since, priority, limit).await
    }
    async fn delete_frames_for_stream(&self, stream: StreamId) -> DomainResult<()> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        self.inner.delete_frames_for_stream(stream).await
    }
}

#[tokio::test]
async fn test_generate_frames_unknown_commit_outcome_keeps_frames_and_claim() {
    let repository = Arc::new(LostCommitRepository::default());
    let store = Arc::new(CountingFrameStore::default());
    let state = PjsAppState::with_stores(
        Arc::clone(&repository),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&store),
    );
    let api = create_pjs_router().with_state(state);
    let (_, stream) = started_stream(&api, None).await;
    let generate = format!("{stream}/generate-frames");

    let (status, body) = call(&api, None, "POST", &generate, Some(json!({}))).await;

    assert!(!status.is_success(), "{status}: {body}");
    // The one delete is the purge that precedes every append.
    assert_eq!(store.deletes.load(Ordering::SeqCst), 1);
    assert_eq!(repository.abandons.load(Ordering::SeqCst), 0);
    let id = store.stream.lock().expect("lock").expect("append seen");
    let page = store
        .inner
        .get_frames(id, None, None, None)
        .await
        .expect("frames");
    assert!(page.total_matching > 0);
    let (status, body) = call(&api, None, "POST", &generate, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "claim is held: {body}");
}
