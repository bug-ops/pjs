//! Session and stream queries answer with summaries that carry no stream documents.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::sync::Arc;

use axum::{Router, http::StatusCode};
use batch25_support::{call, started_stream};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use serde_json::{Value, json};

/// Held by the document of every stream `started_stream` creates.
const DOCUMENT_TEXT: &str = "secret";

const SESSION_KEYS: [&str; 12] = [
    "client_info",
    "completed_at",
    "created_at",
    "expires_at",
    "id",
    "ip_address",
    "max_concurrent_streams",
    "state",
    "stats",
    "stream_count",
    "updated_at",
    "user_agent",
];

const STREAM_KEYS: [&str; 7] = [
    "completed_at",
    "created_at",
    "id",
    "session_id",
    "state",
    "stats",
    "updated_at",
];

fn router() -> Router {
    create_pjs_router().with_state(PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    ))
}

async fn get(router: &Router, uri: &str) -> Value {
    let (status, body) = call(router, None, "GET", uri, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

/// The layout of a body: keys and array lengths, without the scalar values.
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), shape(v))).collect(),
        Value::Array(items) => items.iter().map(shape).collect(),
        _ => Value::Null,
    }
}

#[tokio::test]
async fn test_query_responses_are_summaries_without_documents() {
    let router = router();
    let (session_id, stream_uri) = started_stream(&router, None).await;
    let stream_id = stream_uri.rsplit('/').next().expect("stream id");
    let session_uri = format!("/pjs/sessions/{session_id}");

    for uri in ["/pjs/sessions", "/pjs/sessions/search"] {
        let body = get(&router, uri).await;
        assert!(!body.to_string().contains(DOCUMENT_TEXT), "{uri}: {body}");
        assert_eq!(keys(&body), ["has_more", "sessions", "total_count"]);
        assert_eq!(keys(&body["sessions"][0]), SESSION_KEYS, "{uri}");
        assert_eq!(body["sessions"][0]["id"], session_id.as_str());
        assert_eq!(body["sessions"][0]["stream_count"], 1);
    }

    let body = get(&router, &session_uri).await;
    assert!(!body.to_string().contains(DOCUMENT_TEXT), "{body}");
    assert_eq!(keys(&body), ["session", "stream_ids"]);
    assert_eq!(keys(&body["session"]), SESSION_KEYS);
    assert_eq!(body["stream_ids"], json!([stream_id]));

    let body = get(&router, &stream_uri).await;
    assert!(!body.to_string().contains(DOCUMENT_TEXT), "{body}");
    assert_eq!(keys(&body), ["stream"]);
    assert_eq!(keys(&body["stream"]), STREAM_KEYS);
    assert_eq!(body["stream"]["id"], stream_id);
    assert_eq!(body["stream"]["session_id"], session_id.as_str());
    assert_eq!(body["stream"]["state"], "Streaming");
}

#[tokio::test]
async fn test_listing_layout_does_not_grow_with_streams() {
    let router = router();
    let (session_id, _) = started_stream(&router, None).await;
    let before = get(&router, "/pjs/sessions").await;

    let streams = format!("/pjs/sessions/{session_id}/streams");
    for _ in 0..8 {
        let body = Some(json!({"data": {"id": 2}}));
        let (status, body) = call(&router, None, "POST", &streams, body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let after = get(&router, "/pjs/sessions").await;

    assert_eq!(after["sessions"][0]["stream_count"], 9);
    assert_eq!(shape(&before), shape(&after));
}
