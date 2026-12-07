//! Acceptance tests for #889 (a failed append keeps the stream retryable) and
//! #888 (no frames survive a close that races a generation): store, then commit.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use axum::{Router, http::StatusCode};
use batch25_support::{call, started_stream};
use pjson_rs::domain::{
    DomainError, DomainResult,
    entities::Frame,
    ports::{FrameStoreGat, NoopDictionaryStore, gat::FrameStorePage},
    value_objects::{Priority, StreamId},
};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use serde_json::json;
use tokio::sync::Semaphore;
use tokio::time::timeout;

struct ScriptedFrameStore {
    inner: InMemoryFrameStore,
    fail_next_append: AtomicBool,
    pause_appends: AtomicBool,
    entered: Semaphore,
    release: Semaphore,
    stream: Mutex<Option<StreamId>>,
}

impl ScriptedFrameStore {
    fn new() -> Self {
        Self {
            inner: InMemoryFrameStore::new(),
            fail_next_append: AtomicBool::new(false),
            pause_appends: AtomicBool::new(false),
            entered: Semaphore::new(0),
            release: Semaphore::new(0),
            stream: Mutex::new(None),
        }
    }

    async fn wait_entered(&self) {
        timeout(Duration::from_secs(5), self.entered.acquire())
            .await
            .expect("append reached")
            .expect("open")
            .forget();
    }

    async fn stored(&self) -> usize {
        let stream = self.stream.lock().expect("lock").expect("append seen");
        self.inner
            .get_frames(stream, None, None, None)
            .await
            .expect("frames")
            .total_matching
    }
}

impl FrameStoreGat for ScriptedFrameStore {
    async fn append_frames(&self, stream_id: StreamId, frames: Vec<Frame>) -> DomainResult<()> {
        *self.stream.lock().expect("lock") = Some(stream_id);
        if self.fail_next_append.swap(false, Ordering::SeqCst) {
            return Err(DomainError::InvariantViolation("append failed".into()));
        }
        if self.pause_appends.load(Ordering::SeqCst) {
            self.entered.add_permits(1);
            self.release.acquire().await.expect("open").forget();
        }
        self.inner.append_frames(stream_id, frames).await
    }

    async fn get_frames(
        &self,
        stream_id: StreamId,
        since_sequence: Option<u64>,
        priority_filter: Option<Priority>,
        limit: Option<usize>,
    ) -> DomainResult<FrameStorePage> {
        self.inner
            .get_frames(stream_id, since_sequence, priority_filter, limit)
            .await
    }

    async fn delete_frames_for_stream(&self, stream_id: StreamId) -> DomainResult<()> {
        self.inner.delete_frames_for_stream(stream_id).await
    }
}

fn api() -> (Router, Arc<ScriptedFrameStore>) {
    let store = Arc::new(ScriptedFrameStore::new());
    let state = PjsAppState::with_stores(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&store),
    );
    (create_pjs_router().with_state(state), store)
}

#[tokio::test]
async fn test_generate_frames_failed_append_stores_nothing_and_can_be_retried() {
    let (api, store) = api();
    let (_, stream) = started_stream(&api, None).await;
    let generate = format!("{stream}/generate-frames");
    store.fail_next_append.store(true, Ordering::SeqCst);

    let (status, body) = call(&api, None, "POST", &generate, Some(json!({}))).await;

    assert!(status.is_server_error(), "{status}: {body}");
    assert_eq!(store.stored().await, 0);
    let (status, body) = call(&api, None, "POST", &generate, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(store.stored().await > 0);
}

#[tokio::test]
async fn test_generate_frames_session_closed_during_append_leaves_no_frames() {
    let (api, store) = api();
    let (session, stream) = started_stream(&api, None).await;
    store.pause_appends.store(true, Ordering::SeqCst);
    let generation = tokio::spawn({
        let api = api.clone();
        let uri = format!("{stream}/generate-frames");
        async move { call(&api, None, "POST", &uri, Some(json!({}))).await }
    });
    store.wait_entered().await;

    let close = format!("/pjs/sessions/{session}/close");
    let (status, body) = call(&api, None, "POST", &close, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    store.release.add_permits(1);

    let (status, body) = generation.await.expect("joins");
    assert!(
        matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT),
        "{status}: {body}"
    );
    assert_eq!(store.stored().await, 0);
}

#[tokio::test]
async fn test_generate_frames_cancelled_request_still_delivers_and_rejects_a_second_claim() {
    let (api, store) = api();
    let (_, stream) = started_stream(&api, None).await;
    let generate = format!("{stream}/generate-frames");
    store.pause_appends.store(true, Ordering::SeqCst);
    let request = tokio::spawn({
        let api = api.clone();
        let uri = generate.clone();
        async move { call(&api, None, "POST", &uri, Some(json!({}))).await }
    });
    store.wait_entered().await;

    let (status, body) = timeout(
        Duration::from_secs(5),
        call(&api, None, "POST", &generate, Some(json!({}))),
    )
    .await
    .expect("a second delivery must not wait for the first");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    request.abort();
    let _ = request.await;
    store.release.add_permits(1);

    timeout(Duration::from_secs(5), async {
        while store.stored().await == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("delivery finishes without its request");
}
