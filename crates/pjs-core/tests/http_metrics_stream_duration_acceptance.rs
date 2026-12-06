//! Acceptance tests for #783: `GET .../frames/stream` records its whole body
//! lifetime in the `http_stream_duration_seconds{format}` histogram
//! (`ndjson` or `sse`), once per request, also when the client drops the body
//! without reading it. `http_request_duration_seconds` keeps measuring time to
//! the response head.
//!
//! One recorder per process, so the whole flow runs in one test with a fixed
//! order of requests and exact counts.

#![cfg(all(feature = "http-server", feature = "metrics"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod common;
mod http_metrics_support;

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_metrics_support::{scrape_until, value_of};
use pjson_rs::domain::value_objects::{SessionId, StreamId};
use pjson_rs::infrastructure::http::axum_adapter::{PjsAppState, create_pjs_router};
use serde_json::Value as JsonValue;
use tower::ServiceExt;

const COUNT: &str = "http_stream_duration_seconds_count";
const BUCKET: &str = "http_stream_duration_seconds_bucket";
const FRAMES: usize = 3;

async fn seeded_app() -> (Router, SessionId, StreamId) {
    let mut session = common::SessionBuilder::new().build();
    let session_id = session.id();
    let data: serde_json::Map<String, JsonValue> = (0..FRAMES)
        .map(|index| (format!("k{index}"), JsonValue::from(index)))
        .collect();
    let stream_id = session
        .create_stream(JsonValue::Object(data).into())
        .expect("stream created");
    session.start_stream(stream_id).expect("stream started");

    let state = PjsAppState::new(
        Arc::new(common::MockRepository::with_session(session)),
        Arc::new(common::MockEventPublisher::new()),
        Arc::new(common::MockStreamStore::new()),
    );
    let app = create_pjs_router().with_state(state);

    let generate = Request::builder()
        .method("POST")
        .uri(format!(
            "/pjs/sessions/{session_id}/streams/{stream_id}/generate-frames"
        ))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(format!(r#"{{"max_frames":{FRAMES}}}"#)))
        .expect("request builds");
    let response = app.clone().oneshot(generate).await.expect("responds");
    assert_eq!(response.status(), StatusCode::OK);
    (app, session_id, stream_id)
}

fn stream_request(session_id: SessionId, stream_id: StreamId, accept: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(format!(
            "/pjs/sessions/{session_id}/streams/{stream_id}/frames/stream"
        ))
        .header(header::ACCEPT, accept)
        .body(Body::empty())
        .expect("request builds")
}

async fn read_body(app: &Router, request: Request<Body>) {
    let response = app.clone().oneshot(request).await.expect("responds");
    assert_eq!(response.status(), StatusCode::OK);
    axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
}

fn count(body: &str, format: &str) -> Option<f64> {
    value_of(body, COUNT, &[("format", format)])
}

#[tokio::test]
async fn test_stream_route_records_one_stream_duration_sample_per_request() {
    let (app, session_id, stream_id) = seeded_app().await;

    read_body(
        &app,
        stream_request(session_id, stream_id, "application/x-ndjson"),
    )
    .await;
    let body = scrape_until(&app, |body| count(body, "ndjson") == Some(1.0)).await;
    assert_eq!(count(&body, "ndjson"), Some(1.0), "{body}");
    assert_eq!(count(&body, "sse"), None, "{body}");
    assert!(
        body.contains("# TYPE http_stream_duration_seconds histogram"),
        "the series must be a histogram with buckets, not a summary: {body}"
    );
    assert!(
        value_of(&body, BUCKET, &[("format", "ndjson"), ("le", "300")]).is_some(),
        "no `le=\"300\"` bucket for ndjson: {body}"
    );

    read_body(
        &app,
        stream_request(session_id, stream_id, "text/event-stream"),
    )
    .await;
    let body = scrape_until(&app, |body| count(body, "sse") == Some(1.0)).await;
    assert_eq!(count(&body, "sse"), Some(1.0), "{body}");
    assert_eq!(count(&body, "ndjson"), Some(1.0), "{body}");
    assert!(
        value_of(&body, BUCKET, &[("format", "sse"), ("le", "300")]).is_some(),
        "no `le=\"300\"` bucket for sse: {body}"
    );

    let response = app
        .clone()
        .oneshot(stream_request(
            session_id,
            stream_id,
            "application/x-ndjson",
        ))
        .await
        .expect("responds");
    assert_eq!(response.status(), StatusCode::OK);
    drop(response);
    let body = scrape_until(&app, |body| count(body, "ndjson") == Some(2.0)).await;
    assert_eq!(
        count(&body, "ndjson"),
        Some(2.0),
        "a body dropped before it was read must still record its lifetime: {body}"
    );
}
