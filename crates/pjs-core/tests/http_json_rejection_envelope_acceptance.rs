//! Every route with a JSON body answers a rejected body with the JSON error
//! envelope, not with axum's plain-text rejection (#1000).

#![cfg(feature = "http-server")]
#![expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use pjson_rs::{
    domain::value_objects::StreamId, infrastructure::http::axum_adapter::create_pjs_router,
};
use tower::ServiceExt;

/// Posts `body` to each JSON route and checks status and error envelope.
async fn assert_rejected(content_type: &str, body: &str, status: StatusCode) {
    let session = common::SessionBuilder::new().build();
    let session_id = session.id();
    let app = create_pjs_router().with_state(common::create_test_app_state_with_session(session));
    let stream_id = StreamId::new();

    // Failures name the route by a static label: CodeQL flags ids in assert messages.
    for (route, uri) in [
        ("create session", "/pjs/sessions".to_owned()),
        (
            "create stream",
            format!("/pjs/sessions/{session_id}/streams"),
        ),
        (
            "generate frames",
            format!("/pjs/sessions/{session_id}/streams/{stream_id}/generate-frames"),
        ),
    ] {
        let request = Request::builder()
            .uri(&uri)
            .method("POST")
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body.to_owned()))
            .unwrap();

        let response = app.clone().oneshot(request).await.unwrap();

        assert_eq!(response.status(), status, "{route}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json",
            "{route}"
        );
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            envelope["error"].is_string(),
            "{route}: no string `error` field"
        );
    }
}

#[tokio::test]
async fn malformed_json_answers_the_error_envelope() {
    assert_rejected("application/json", "{bad", StatusCode::BAD_REQUEST).await;
}

#[tokio::test]
async fn mistyped_json_answers_the_error_envelope() {
    assert_rejected("application/json", r#""mistyped""#, StatusCode::BAD_REQUEST).await;
}

#[tokio::test]
async fn foreign_content_type_answers_the_error_envelope() {
    assert_rejected("text/plain", "{}", StatusCode::UNSUPPORTED_MEDIA_TYPE).await;
}
