//! `POST .../streams` reads the body itself and decodes it later; the body limit
//! still answers with the JSON error envelope (#1000).

#![cfg(feature = "http-server")]

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use pjson_rs::infrastructure::http::axum_adapter::create_pjs_router;
use tower::ServiceExt;

mod common;

#[tokio::test]
async fn an_oversized_stream_body_answers_the_error_envelope() {
    let session = common::SessionBuilder::new().build();
    let uri = format!("/pjs/sessions/{}/streams", session.id());
    let app = create_pjs_router().with_state(common::create_test_app_state_with_session(session));
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(vec![b' '; 10 * 1024 * 1024 + 1]))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();

    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(envelope["error"].is_string(), "{envelope}");
}
