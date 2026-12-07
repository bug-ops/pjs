//! Shared helpers of the batch-25 HTTP acceptance tests.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

pub async fn call(
    router: &Router,
    key: Option<(&str, &str)>,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some((name, value)) = key {
        request = request.header(name, value);
    }
    let request = request
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("request builds");
    let response = router.clone().oneshot(request).await.expect("responds");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Creates and starts a stream, returning `(session_id, stream base URI)`.
pub async fn started_stream(router: &Router, key: Option<(&str, &str)>) -> (String, String) {
    let (status, body) = call(router, key, "POST", "/pjs/sessions", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let session = body["session_id"].as_str().expect("session_id").to_owned();
    let uri = format!("/pjs/sessions/{session}/streams");
    let data = json!({"data": {"id": 1, "name": "secret"}});
    let (status, body) = call(router, key, "POST", &uri, Some(data)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stream = format!("{uri}/{}", body["stream_id"].as_str().expect("stream_id"));
    let (status, body) = call(router, key, "POST", &format!("{stream}/start"), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (session, stream)
}
