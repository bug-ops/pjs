//! Acceptance tests for the REST stream lifecycle: #862, #829, #861, #863, #864,
//! #855 and #859 (plan contracts 1-7).

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::sync::{
    Arc,
    atomic::{AtomicI64, AtomicUsize, Ordering},
};

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use jiff::{SignedDuration, Timestamp};
use pjson_rs::domain::{
    aggregates::{StreamSession, stream_session::SessionConfig},
    ports::{
        StreamRepositoryGat,
        dictionary_store::{DictionaryFuture, DictionaryStore},
    },
    value_objects::SessionId,
};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use pjson_rs_domain::{clock::TimeProvider, value_objects::TrainedDictionary};
use serde_json::{Value, json};
use tower::ServiceExt;

#[derive(Default)]
struct RecordingDictionaryStore {
    samples: AtomicUsize,
    evicted: AtomicUsize,
}

impl DictionaryStore for RecordingDictionaryStore {
    fn get_dictionary<'a>(
        &'a self,
        _: SessionId,
    ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
        Box::pin(async { Ok(None) })
    }

    fn train_if_ready<'a>(&'a self, _: SessionId, _: Vec<u8>) -> DictionaryFuture<'a, ()> {
        self.samples.fetch_add(1, Ordering::SeqCst);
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

struct Api {
    router: Router,
    repository: Arc<GatInMemoryStreamRepository>,
    dictionary: Arc<RecordingDictionaryStore>,
}

impl Api {
    fn new() -> Self {
        let repository = Arc::new(GatInMemoryStreamRepository::new());
        let dictionary = Arc::new(RecordingDictionaryStore::default());
        let state = PjsAppState::with_dictionary_store(
            Arc::clone(&repository),
            Arc::new(InMemoryEventPublisher::new()),
            Arc::clone(&dictionary) as Arc<dyn DictionaryStore>,
        );
        Self {
            router: create_pjs_router().with_state(state),
            repository,
            dictionary,
        }
    }

    async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
            .expect("request builds");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("router responds");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body reads");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn session(&self) -> String {
        let (status, body) = self.call("POST", "/pjs/sessions", Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["session_id"].as_str().expect("session_id").to_owned()
    }

    async fn create(&self, session: &str, data: Value) -> (StatusCode, Value) {
        let uri = format!("/pjs/sessions/{session}/streams");
        self.call("POST", &uri, Some(json!({ "data": data }))).await
    }

    /// Creates a stream and returns its base URI.
    async fn stream(&self, session: &str, data: Value) -> String {
        let (status, body) = self.create(session, data).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = body["stream_id"].as_str().expect("stream_id");
        format!("/pjs/sessions/{session}/streams/{id}")
    }

    async fn started(&self, session: &str, data: Value) -> String {
        let stream = self.stream(session, data).await;
        let (status, body) = self.call("POST", &format!("{stream}/start"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        stream
    }

    async fn generate(&self, stream: &str, request: Value) -> (StatusCode, Value) {
        let uri = format!("{stream}/generate-frames");
        self.call("POST", &uri, Some(request)).await
    }
}

fn frames(body: &Value) -> &[Value] {
    body["frames"].as_array().expect("frames array")
}

fn frame_types(body: &Value) -> Vec<&str> {
    frames(body)
        .iter()
        .map(|frame| frame["frame_type"].as_str().expect("frame_type"))
        .collect()
}

// #862
#[tokio::test]
async fn test_generate_frames_empty_objects_are_delivered_as_set_patches() {
    let api = Api::new();
    let session = api.session().await;
    let stream = api
        .started(&session, json!({"a": {}, "b": [], "c": {"d": {}}}))
        .await;

    let (status, body) = api.generate(&stream, json!({})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let paths: Vec<&str> = frames(&body)
        .iter()
        .filter_map(|frame| frame["payload"]["patches"].as_array())
        .flatten()
        .filter_map(|patch| patch["path"].as_str())
        .collect();
    assert!(paths.contains(&"$.a"), "{paths:?}");
    assert!(paths.contains(&"$.c.d"), "{paths:?}");
}

// #829, contract 1
#[tokio::test]
async fn test_generate_frames_emits_skeleton_first_complete_last_and_completes_stream() {
    let api = Api::new();
    let session = api.session().await;
    let stream = api.started(&session, json!({"id": 1, "name": "x"})).await;

    let (status, body) = api.generate(&stream, json!({})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let types = frame_types(&body);
    assert_eq!(types.first(), Some(&"Skeleton"), "{types:?}");
    assert_eq!(types.last(), Some(&"Complete"), "{types:?}");
    let sequences: Vec<u64> = frames(&body)
        .iter()
        .map(|frame| frame["sequence"].as_u64().expect("sequence"))
        .collect();
    assert!(
        sequences.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "{sequences:?}"
    );
    let (_, page) = api.call("GET", &format!("{stream}/frames"), None).await;
    assert_eq!(frame_types(&page), types);
    let (status, body) = api.generate(&stream, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

// #829, user decision 2
#[tokio::test]
async fn test_generate_frames_threshold_filtered_data_still_completes_stream() {
    let api = Api::new();
    let session = api.session().await;
    let stream = api.started(&session, json!({"debug": 1})).await;

    let (status, body) = api
        .generate(&stream, json!({"priority_threshold": 255}))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(frame_types(&body), ["Skeleton", "Complete"]);
    let (status, body) = api.generate(&stream, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

// #829, user decision 3
#[tokio::test]
async fn test_generate_frames_max_frames_1000_serves_1002_frames_in_one_page() {
    let api = Api::new();
    let session = api.session().await;
    let items: Vec<u32> = (0..1000).collect();
    let data: serde_json::Map<String, Value> = items
        .iter()
        .map(|i| (format!("k{i}"), Value::from(*i)))
        .collect();
    let stream = api.started(&session, Value::Object(data)).await;

    let (status, body) = api.generate(&stream, json!({"max_frames": 1000})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(frames(&body).len(), 1002);
    let (status, page) = api
        .call("GET", &format!("{stream}/frames?limit=1002"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(frames(&page).len(), 1002);
}

// #861: a generated stream releases its slot (default limit 10)
#[tokio::test]
async fn test_session_accepts_150_sequential_streams_and_retains_the_newest_100() {
    let api = Api::new();
    let session = api.session().await;
    let mut streams = Vec::new();
    for i in 0..150 {
        let stream = api.started(&session, json!({ "id": i })).await;
        let (status, body) = api.generate(&stream, json!({})).await;
        assert_eq!(status, StatusCode::OK, "stream {i}: {body}");
        streams.push(stream);
    }

    // M9: eviction follows finish order, so exactly the first 50 are gone.
    for (i, stream) in streams.iter().enumerate() {
        let expected = if i < 50 {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::OK
        };
        let (status, _) = api.call("GET", stream, None).await;
        assert_eq!(status, expected, "stream {i}");
        let (status, _) = api.call("GET", &format!("{stream}/frames"), None).await;
        assert_eq!(status, expected, "frames of stream {i}");
    }
}

// #861 and #863: the 11th concurrent stream is a conflict, cancel frees a slot
#[tokio::test]
async fn test_stream_limit_answers_409_and_cancel_releases_a_slot() {
    let api = Api::new();
    let session = api.session().await;
    let mut streams = Vec::new();
    for i in 0..10 {
        streams.push(api.stream(&session, json!({ "id": i })).await);
    }
    let (status, body) = api.create(&session, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let (status, body) = api
        .call("POST", &format!("{}/cancel", streams[0]), None)
        .await;

    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = api.create(&session, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = api
        .call("POST", &format!("{}/cancel", streams[0]), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

// #861, contract 4, and #859
#[tokio::test]
async fn test_close_session_answers_204_once_and_evicts_the_dictionary() {
    let api = Api::new();
    let session = api.session().await;
    api.stream(&session, json!({})).await;
    let close = format!("/pjs/sessions/{session}/close");

    let (status, body) = api.call("POST", &close, None).await;

    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(api.dictionary.evicted.load(Ordering::SeqCst), 1);
    let (status, body) = api.call("POST", &close, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let unknown = format!("/pjs/sessions/{}/close", SessionId::new());
    let (status, _) = api.call("POST", &unknown, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// #863
async fn assert_state_conflict(start: bool, action: &str) {
    let api = Api::new();
    let session = api.session().await;
    let stream = if start {
        api.started(&session, json!({})).await
    } else {
        api.stream(&session, json!({})).await
    };

    let (status, body) = api
        .call("POST", &format!("{stream}/{action}"), Some(json!({})))
        .await;

    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[tokio::test]
async fn test_generate_before_start_answers_409() {
    assert_state_conflict(false, "generate-frames").await;
}

#[tokio::test]
async fn test_start_twice_answers_409() {
    assert_state_conflict(true, "start").await;
}

// #864, contract 7 (Q2: aggregate with a fake clock saved through the shared repository)
#[tokio::test]
async fn test_expired_session_reports_expired_and_refuses_data_operations() {
    let api = Api::new();
    let clock = Arc::new(FakeClock {
        start: Timestamp::now(),
        offset_secs: AtomicI64::new(0),
    });
    let mut aggregate = StreamSession::with_time_provider(
        SessionConfig::default(),
        Arc::clone(&clock) as Arc<dyn TimeProvider>,
    );
    aggregate.activate().expect("activate");
    let session = aggregate.id().to_string();
    api.repository
        .save_session(aggregate)
        .await
        .expect("save session");
    let running = api.started(&session, json!({"id": 1})).await;
    let pending = api.stream(&session, json!({"id": 2})).await;
    clock.offset_secs.store(8 * 24 * 3600, Ordering::SeqCst);

    let (_, body) = api
        .call("GET", &format!("/pjs/sessions/{session}"), None)
        .await;
    assert_eq!(body["session"]["state"], "Expired", "{body}");
    let (status, _) = api.call("POST", &format!("{pending}/start"), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "start");
    let (status, _) = api.generate(&running, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "generate");
    let (status, _) = api.create(&session, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "create");
    let (status, found) = api
        .call("GET", "/pjs/sessions/search?state=Expired", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["total_count"], 1, "{found}");
    let (_, found) = api.call("GET", "/pjs/sessions/search", None).await;
    assert_eq!(found["total_count"], 0, "{found}");
    let (_, stats) = api.call("GET", "/pjs/stats", None).await;
    assert_eq!(stats["active_sessions"], 0, "{stats}");
    let (status, _) = api.call("POST", &format!("{running}/cancel"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "cancel");
    let (status, _) = api
        .call("POST", &format!("/pjs/sessions/{session}/close"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "close");
}

// #1034
#[tokio::test]
async fn test_search_by_the_removed_failed_state_answers_400() {
    let api = Api::new();

    let (status, body) = api
        .call("GET", "/pjs/sessions/search?state=Failed", None)
        .await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("Invalid session state: Failed")),
        "{body}"
    );
}

// #855
#[tokio::test]
async fn test_store_that_wants_no_samples_is_never_trained() {
    let api = Api::new();
    let session = api.session().await;
    let stream = api.started(&session, json!({"id": 1})).await;

    let (status, body) = api.generate(&stream, json!({})).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(api.dictionary.samples.load(Ordering::SeqCst), 0);
}
