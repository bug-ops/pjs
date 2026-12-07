//! `u64` values above `i64::MAX` survive HTTP create, generate and read (#830).

#![cfg(feature = "http-server")]
#![expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod common;

use axum::{
    Router,
    body::Body,
    http::{Request, header},
};
use pjson_rs::infrastructure::http::axum_adapter::create_pjs_router;
use serde_json::Value;
use tower::ServiceExt;

async fn call(app: &Router, method: &str, uri: &str, body: &str) -> String {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert!(
        response.status().is_success(),
        "{method} {uri}: {}",
        response.status()
    );
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn id_of(body: &str, field: &str) -> String {
    let json: Value = serde_json::from_str(body).unwrap();
    json[field].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn test_large_u64_round_trips_through_http() {
    let app = create_pjs_router().with_state(common::create_test_app_state());

    let session = call(&app, "POST", "/pjs/sessions", "{}").await;
    let streams = format!("/pjs/sessions/{}/streams", id_of(&session, "session_id"));
    let document = format!(r#"{{"data":{{"id":{},"hash":{}}}}}"#, u64::MAX, 1_u64 << 63);
    let stream = call(&app, "POST", &streams, &document).await;
    let stream = format!("{streams}/{}", id_of(&stream, "stream_id"));
    call(&app, "POST", &format!("{stream}/start"), "").await;
    call(&app, "POST", &format!("{stream}/generate-frames"), "{}").await;

    let frames = call(&app, "GET", &format!("{stream}/frames"), "").await;

    for exact in [u64::MAX.to_string(), (1_u64 << 63).to_string()] {
        assert!(frames.contains(&exact), "{exact} missing in {frames}");
    }
}
