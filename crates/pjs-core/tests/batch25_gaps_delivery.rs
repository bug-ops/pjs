//! Gap tests for the delivery rollback of #889/#888: the wall limit, a lost
//! claim and a rejected commit whose frames cannot be deleted.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::num::NonZeroUsize;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

use axum::{Router, http::StatusCode};
use batch25_support::{call, started_stream};
use pjson_rs::domain::{
    DomainError, DomainEvent, DomainResult, SessionState, StreamSession,
    aggregates::delivery::{
        CompleteRejected, DELIVERY_LEASE, DELIVERY_WALL_LIMIT, DeliveryEpoch, StreamDelivery,
    },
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
use serde_json::{Value, json};

/// Delegates to the in-memory repository but can reject every commit.
#[derive(Default)]
struct ScriptedRepository {
    inner: GatInMemoryStreamRepository,
    reject: Option<CompleteRejected>,
    abandons: AtomicUsize,
}

impl StreamRepositoryGat for ScriptedRepository {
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
        id: SessionId,
        delivery: StreamDelivery,
    ) -> DomainResult<Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>> {
        match self.reject {
            Some(rejected) => Ok(Err(rejected)),
            None => {
                self.inner
                    .complete_stream_delivery_atomic(id, delivery)
                    .await
            }
        }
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
struct ScriptedFrameStore {
    inner: InMemoryFrameStore,
    hang_append: bool,
    fail_delete_after_append: bool,
    appended: AtomicBool,
    append_dropped: Arc<AtomicBool>,
    deletes: AtomicUsize,
}

struct SetOnDrop(Arc<AtomicBool>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl FrameStoreGat for ScriptedFrameStore {
    async fn append_frames(&self, stream: StreamId, frames: Vec<Frame>) -> DomainResult<()> {
        self.appended.store(true, Ordering::SeqCst);
        if self.hang_append {
            let _dropped = SetOnDrop(Arc::clone(&self.append_dropped));
            std::future::pending::<()>().await;
        }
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
        if self.fail_delete_after_append && self.appended.load(Ordering::SeqCst) {
            return Err(DomainError::InvariantViolation("delete failed".into()));
        }
        self.inner.delete_frames_for_stream(stream).await
    }
}

struct Fixture {
    api: Router,
    repository: Arc<ScriptedRepository>,
    store: Arc<ScriptedFrameStore>,
    generate: String,
}

impl Fixture {
    async fn new(reject: Option<CompleteRejected>, store: ScriptedFrameStore) -> Self {
        let repository = Arc::new(ScriptedRepository {
            reject,
            ..ScriptedRepository::default()
        });
        let store = Arc::new(store);
        let state = PjsAppState::with_stores(
            Arc::clone(&repository),
            Arc::new(InMemoryEventPublisher::new()),
            Arc::new(NoopDictionaryStore),
            Arc::clone(&store),
        );
        let api = create_pjs_router().with_state(state);
        let (_, stream) = started_stream(&api, None).await;
        Self {
            api,
            repository,
            store,
            generate: format!("{stream}/generate-frames"),
        }
    }

    async fn generate(&self) -> (StatusCode, Value) {
        call(&self.api, None, "POST", &self.generate, Some(json!({}))).await
    }

    /// `(frame deletes, claim releases)`; the first delete is the purge.
    fn rollback(&self) -> (usize, usize) {
        (
            self.store.deletes.load(Ordering::SeqCst),
            self.repository.abandons.load(Ordering::SeqCst),
        )
    }
}

#[tokio::test]
async fn test_deliver_lost_claim_neither_deletes_nor_releases() {
    let reject = Some(CompleteRejected::ClaimLost);
    let fixture = Fixture::new(reject, ScriptedFrameStore::default()).await;

    let (status, body) = fixture.generate().await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(fixture.rollback(), (1, 0));
}

#[tokio::test]
async fn test_deliver_not_deliverable_releases_only_after_a_successful_delete() {
    for (fail_delete_after_append, releases) in [(false, 1), (true, 0)] {
        let store = ScriptedFrameStore {
            fail_delete_after_append,
            ..ScriptedFrameStore::default()
        };
        let reject = Some(CompleteRejected::StreamNotDeliverable);
        let fixture = Fixture::new(reject, store).await;

        let (status, body) = fixture.generate().await;

        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(fixture.rollback(), (2, releases));
    }
}

#[tokio::test(start_paused = true)]
async fn test_deliver_wall_limit_cancels_the_write_and_keeps_the_claim() {
    let store = ScriptedFrameStore {
        hang_append: true,
        ..ScriptedFrameStore::default()
    };
    let fixture = Fixture::new(None, store).await;

    let started = tokio::time::Instant::now();

    let (status, body) = fixture.generate().await;
    // The HTTP request timeout equals the wall limit and may answer first.
    tokio::time::timeout(Duration::from_secs(1), async {
        while !fixture.store.append_dropped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the wall limit cancels the write");

    // Inside the lease on both the Tokio and the system clock, so the 409 below
    // does not depend on which one the lease reads.
    let elapsed = started.elapsed();
    assert!(
        (DELIVERY_WALL_LIMIT..DELIVERY_LEASE).contains(&elapsed),
        "{elapsed:?}"
    );
    assert!(!status.is_success(), "{status}: {body}");
    assert_eq!(fixture.rollback(), (1, 0));
    let (status, body) = fixture.generate().await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}
