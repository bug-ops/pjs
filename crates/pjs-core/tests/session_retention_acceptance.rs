//! Session retention: the session and byte limits of the in-memory repository
//! and the eviction of closed and expired sessions.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::num::NonZeroUsize;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering},
};
use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use batch25_support::{call, started_stream};
use jiff::{SignedDuration, Timestamp};
use pjson_rs::application::{
    commands::{
        CreateSessionCommand, CreateStreamCommand, GenerateFramesCommand, StartStreamCommand,
    },
    handlers::{CommandHandlerGat, command_handlers::SessionCommandHandler},
};
use pjson_rs::domain::{
    DomainResult,
    aggregates::{ClientText, StreamSession, stream_session::SessionConfig},
    config::limits::DEFAULT_MAX_RETAINED_BYTES,
    entities::Frame,
    ports::{
        FrameStoreGat, NoopDictionaryStore, StreamRepositoryGat,
        dictionary_store::{DictionaryFuture, DictionaryStore},
        gat::FrameStorePage,
    },
    value_objects::{JsonData, Priority, SessionId, StreamId},
};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use pjson_rs_domain::{clock::TimeProvider, value_objects::TrainedDictionary};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tower::ServiceExt;

/// Frame store whose appends can be held back.
struct GatedFrameStore {
    inner: InMemoryFrameStore,
    pause_appends: AtomicBool,
    entered: Semaphore,
    release: Semaphore,
}

impl Default for GatedFrameStore {
    fn default() -> Self {
        Self {
            inner: InMemoryFrameStore::new(),
            pause_appends: AtomicBool::new(false),
            entered: Semaphore::new(0),
            release: Semaphore::new(0),
        }
    }
}

impl GatedFrameStore {
    async fn stored(&self, stream_id: StreamId) -> usize {
        self.inner
            .get_frames(stream_id, None, None, None)
            .await
            .expect("frames")
            .total_matching
    }
}

impl FrameStoreGat for GatedFrameStore {
    async fn append_frames(&self, stream_id: StreamId, frames: Vec<Frame>) -> DomainResult<()> {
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

#[derive(Default)]
struct CountingDictionaryStore {
    evicted: AtomicUsize,
}

impl DictionaryStore for CountingDictionaryStore {
    fn get_dictionary<'a>(
        &'a self,
        _: SessionId,
    ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
        Box::pin(async { Ok(None) })
    }

    fn train_if_ready<'a>(&'a self, _: SessionId, _: Vec<u8>) -> DictionaryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn wants_samples(&self, _: SessionId) -> bool {
        false
    }

    fn evict_session<'a>(&'a self, _: SessionId) -> DictionaryFuture<'a, ()> {
        self.evicted.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

struct FakeClock {
    start: Timestamp,
    offset_secs: AtomicI64,
}

impl TimeProvider for FakeClock {
    fn now(&self) -> Timestamp {
        self.start + SignedDuration::from_secs(self.offset_secs.load(Ordering::SeqCst))
    }
}

fn api(max_sessions: usize) -> (Router, Arc<GatedFrameStore>) {
    api_with(max_sessions, DEFAULT_MAX_RETAINED_BYTES)
}

fn api_with(
    max_sessions: usize,
    max_retained_bytes: NonZeroUsize,
) -> (Router, Arc<GatedFrameStore>) {
    let max_sessions = NonZeroUsize::new(max_sessions).expect("non-zero");
    let frames = Arc::new(GatedFrameStore::default());
    let state = PjsAppState::with_stores(
        Arc::new(GatInMemoryStreamRepository::with_limits(
            max_sessions,
            max_retained_bytes,
        )),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&frames),
    );
    (create_pjs_router().with_state(state), frames)
}

async fn create_session(router: &Router) -> StatusCode {
    call(router, None, "POST", "/pjs/sessions", Some(json!({})))
        .await
        .0
}

async fn close_session(router: &Router, session: &str) {
    let uri = format!("/pjs/sessions/{session}/close");
    let (status, body) = call(router, None, "POST", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

fn stream_id(stream_uri: &str) -> StreamId {
    let (_, id) = stream_uri.rsplit_once('/').expect("stream uri");
    StreamId::from_string(id).expect("stream id")
}

#[tokio::test]
async fn test_session_above_the_limit_answers_503_with_retry_after() {
    let (api, _) = api(1);
    assert_eq!(create_session(&api).await, StatusCode::OK);
    let request = Request::post("/pjs/sessions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .expect("request builds");

    let response = api.oneshot(request).await.expect("responds");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::RETRY_AFTER], "60");
}

#[tokio::test]
async fn test_new_session_takes_the_place_of_a_closed_one_within_the_grace() {
    let (api, frames) = api(1);
    let (session, stream) = started_stream(&api, None).await;
    let generate = format!("{stream}/generate-frames");
    let (status, body) = call(&api, None, "POST", &generate, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    close_session(&api, &session).await;
    let uri = format!("/pjs/sessions/{session}");
    let (status, _) = call(&api, None, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "kept while there is room");

    assert_eq!(create_session(&api).await, StatusCode::OK);

    let (status, _) = call(&api, None, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(frames.stored(stream_id(&stream)).await, 0);
}

#[tokio::test]
async fn test_session_with_a_delivery_in_flight_is_evicted_only_after_it() {
    let (api, frames) = api(1);
    let (session, stream) = started_stream(&api, None).await;
    frames.pause_appends.store(true, Ordering::SeqCst);
    let generation = tokio::spawn({
        let api = api.clone();
        let uri = format!("{stream}/generate-frames");
        async move { call(&api, None, "POST", &uri, Some(json!({}))).await }
    });
    frames.entered.acquire().await.expect("open").forget();
    close_session(&api, &session).await;

    assert_eq!(create_session(&api).await, StatusCode::SERVICE_UNAVAILABLE);

    frames.release.add_permits(1);
    let (status, body) = generation.await.expect("joins");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(create_session(&api).await, StatusCode::OK);
    assert_eq!(frames.stored(stream_id(&stream)).await, 0);
}

#[tokio::test]
async fn test_document_that_outgrows_the_session_when_delivered_answers_400() {
    let (api, _) = api(1);
    let (status, body) = call(&api, None, "POST", "/pjs/sessions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let session = body["session_id"].as_str().expect("session_id");
    // Under 200 KiB on the wire; every one of the patches repeats the key.
    let leaves: serde_json::Map<_, _> = (0..8_000).map(|i| (i.to_string(), json!(1))).collect();
    let mut data = serde_json::Map::new();
    data.insert("k".repeat(64 * 1024), leaves.into());

    let uri = format!("/pjs/sessions/{session}/streams");
    let (status, body) = call(&api, None, "POST", &uri, Some(json!({"data": data}))).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn test_stream_above_the_byte_budget_answers_503_until_a_session_ends() {
    // Room for one small stream, not for two.
    let (api, _) = api_with(8, NonZeroUsize::new(16 * 1024).expect("non-zero"));
    let (first, _) = started_stream(&api, None).await;
    let (status, body) = call(&api, None, "POST", "/pjs/sessions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let streams = format!(
        "/pjs/sessions/{}/streams",
        body["session_id"].as_str().expect("session_id")
    );
    let create = || call(&api, None, "POST", &streams, Some(json!({"data": [1]})));
    let (status, body) = create().await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");

    close_session(&api, &first).await;
    let (status, body) = create().await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = format!("/pjs/sessions/{first}");
    let (status, _) = call(&api, None, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_create_that_the_session_refuses_evicts_nothing() {
    // Room for one small stream, not for two.
    let (api, _) = api_with(8, NonZeroUsize::new(16 * 1024).expect("non-zero"));
    let session = |body: Value| {
        let api = &api;
        async move {
            let (status, body) = call(api, None, "POST", "/pjs/sessions", Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["session_id"].as_str().expect("session_id").to_owned()
        }
    };
    let create = |session: String| {
        let api = &api;
        async move {
            let uri = format!("/pjs/sessions/{session}/streams");
            call(api, None, "POST", &uri, Some(json!({"data": [1]}))).await
        }
    };
    let full = session(json!({"max_concurrent_streams": 1})).await;
    let (status, body) = create(full.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let closed = session(json!({})).await;
    close_session(&api, &closed).await;

    for refused in [full, closed.clone()] {
        let (status, body) = create(refused).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
    }
    let (status, body) = create(SessionId::new().to_string()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let uri = format!("/pjs/sessions/{closed}");
    let (status, body) = call(&api, None, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn test_document_larger_than_the_whole_budget_answers_400_and_evicts_nothing() {
    let (api, _) = api_with(8, NonZeroUsize::new(16 * 1024).expect("non-zero"));
    let (closed, _) = started_stream(&api, None).await;
    close_session(&api, &closed).await;
    let (status, body) = call(&api, None, "POST", "/pjs/sessions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = format!(
        "/pjs/sessions/{}/streams",
        body["session_id"].as_str().expect("session_id")
    );

    let data = json!({"data": "x".repeat(32 * 1024)});
    let (status, body) = call(&api, None, "POST", &uri, Some(data)).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let uri = format!("/pjs/sessions/{closed}");
    let (status, _) = call(&api, None, "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn test_client_text_of_a_session_is_stored_cut_to_its_bound() {
    let repository = Arc::new(GatInMemoryStreamRepository::new());
    let state = PjsAppState::new(
        Arc::clone(&repository),
        Arc::new(InMemoryEventPublisher::new()),
    );
    let api = create_pjs_router().with_state(state);
    let request = Request::post("/pjs/sessions")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, "a".repeat(8 * 1024))
        .body(Body::from(
            json!({"client_info": "c".repeat(9 << 20)}).to_string(),
        ))
        .expect("request builds");

    let response = api.oneshot(request).await.expect("responds");

    assert_eq!(response.status(), StatusCode::OK);
    let id = repository.all_session_ids()[0];
    let session = repository.find_session(id).await.expect("find");
    let client = session.expect("stored").client().clone();
    for text in [client.label, client.user_agent] {
        assert_eq!(text.expect("kept").as_str().len(), ClientText::MAX_BYTES);
    }
}

#[tokio::test]
async fn test_stream_retired_for_size_loses_its_frames() {
    let frames = Arc::new(InMemoryFrameStore::new());
    let handler = SessionCommandHandler::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&frames),
    );
    let session = handler
        .handle(CreateSessionCommand {
            config: SessionConfig::default(),
            client: Default::default(),
            owner: Default::default(),
        })
        .await
        .expect("session");
    let mut streams = Vec::new();
    // Three delivered streams fit in a session, a fourth does not. The memory
    // is reserved and never touched.
    for _ in 0..4 {
        let stream = handler
            .handle(CreateStreamCommand {
                session_id: session.into(),
                source_data: JsonData::String(String::with_capacity(30 << 20)),
                config: None,
            })
            .await
            .expect("stream");
        handler
            .handle(StartStreamCommand {
                session_id: session.into(),
                stream_id: stream.into(),
            })
            .await
            .expect("start");
        handler
            .handle(GenerateFramesCommand {
                session_id: session.into(),
                stream_id: stream.into(),
                priority_threshold: Priority::BACKGROUND.into(),
                max_frames: NonZeroUsize::MIN,
            })
            .await
            .expect("delivery");
        streams.push(stream);
    }

    let mut stored = Vec::new();
    for stream in streams {
        let page = frames
            .get_frames(stream, None, None, None)
            .await
            .expect("frames");
        stored.push(!page.frames.is_empty());
    }
    assert_eq!(stored, [false, true, true, true]);
}

#[tokio::test(start_paused = true)]
async fn test_sweep_evicts_closed_and_expired_sessions_after_the_grace() {
    let repository = Arc::new(GatInMemoryStreamRepository::new());
    let frames = Arc::new(GatedFrameStore::default());
    let dictionary = Arc::new(CountingDictionaryStore::default());
    let state = PjsAppState::with_stores(
        Arc::clone(&repository),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::clone(&dictionary) as Arc<dyn DictionaryStore>,
        Arc::clone(&frames),
    );
    let api = create_pjs_router().with_state(state);
    let clock = Arc::new(FakeClock {
        start: Timestamp::now(),
        offset_secs: AtomicI64::new(0),
    });
    let mut sessions = Vec::new();
    for _ in 0..3 {
        let mut session = StreamSession::with_time_provider(
            SessionConfig::default(),
            Arc::clone(&clock) as Arc<dyn TimeProvider>,
        );
        session.activate().expect("activate");
        let id = session.id();
        repository.save_session(session).await.expect("save");
        let streams = format!("/pjs/sessions/{id}/streams");
        let (status, body) = call(&api, None, "POST", &streams, Some(json!({"data": [1]}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let stream = format!("{streams}/{}", body["stream_id"].as_str().expect("stream"));
        for (step, body) in [("start", None), ("generate-frames", Some(json!({})))] {
            let uri = format!("{stream}/{step}");
            let (status, body) = call(&api, None, "POST", &uri, body).await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        sessions.push((id, stream_id(&stream)));
    }
    let [closed, expired, live] = sessions[..] else {
        unreachable!("three sessions were created");
    };
    close_session(&api, &closed.0.to_string()).await;
    let after_close = dictionary.evicted.load(Ordering::SeqCst);
    // The default timeout is an hour: `expired` ran out 5 minutes ago, `live`
    // was extended past that.
    let mut extended = repository
        .find_session(live.0)
        .await
        .expect("find")
        .expect("stored");
    extended
        .extend_timeout(3600.try_into().expect("timeout"))
        .expect("extend");
    repository.save_session(extended).await.expect("save");

    clock.offset_secs.store(299, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(repository.session_count(), 3, "within the grace");

    clock.offset_secs.store(3600 + 300, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(60)).await;

    assert_eq!(repository.all_session_ids(), [live.0]);
    assert_eq!(frames.stored(closed.1).await, 0);
    assert_eq!(frames.stored(expired.1).await, 0);
    assert!(frames.stored(live.1).await > 0);
    assert_eq!(dictionary.evicted.load(Ordering::SeqCst), after_close + 2);
}

#[tokio::test(start_paused = true)]
async fn test_sweep_makes_its_first_pass_after_one_interval() {
    let repository = Arc::new(GatInMemoryStreamRepository::new());
    let _state = PjsAppState::new(
        Arc::clone(&repository),
        Arc::new(InMemoryEventPublisher::new()),
    );
    let clock = Arc::new(FakeClock {
        start: Timestamp::now(),
        offset_secs: AtomicI64::new(0),
    });
    let mut session = StreamSession::with_time_provider(
        SessionConfig::default(),
        Arc::clone(&clock) as Arc<dyn TimeProvider>,
    );
    session.activate().expect("activate");
    session.close().expect("close");
    repository.save_session(session).await.expect("save");
    clock.offset_secs.store(3600, Ordering::SeqCst);

    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(repository.session_count(), 1);

    tokio::time::sleep(Duration::from_mins(1)).await;
    assert_eq!(repository.session_count(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_sweep_stops_when_the_state_is_dropped() {
    let tasks = || {
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
    };
    let repository = Arc::new(GatInMemoryStreamRepository::new());
    let state = PjsAppState::new(
        Arc::clone(&repository),
        Arc::new(InMemoryEventPublisher::new()),
    );
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(tasks(), 1);

    drop(state);
    assert_eq!(
        Arc::strong_count(&repository),
        1,
        "the sweep keeps nothing alive"
    );
    tokio::time::sleep(Duration::from_secs(60)).await;

    assert_eq!(tasks(), 0);
}

#[test]
fn test_state_is_created_without_a_runtime() {
    let _state = PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    );
}
