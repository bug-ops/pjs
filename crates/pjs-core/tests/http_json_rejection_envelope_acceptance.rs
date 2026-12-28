//! Every route with a JSON body answers a rejected body with the JSON error
//! envelope, not with axum's plain-text rejection (#1000). The `error` text
//! stays short however much of the request it quotes.

#![cfg(feature = "http-server")]
#![expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod common;

use std::net::{Ipv4Addr, SocketAddr};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use pjson_rs::{
    domain::value_objects::StreamId,
    infrastructure::http::{
        ConnectionLimits, ShutdownConfig, axum_adapter::create_pjs_router, serve_with_limits,
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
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

/// Sends one HTTP/1.0 request, so that the response is not chunked, and
/// returns its status line and body.
async fn exchange(addr: SocketAddr, method: &str, uri: &str, body: &str) -> (String, Vec<u8>) {
    let mut client = TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "{method} {uri} HTTP/1.0\r\nHost: test\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    client.write_all(head.as_bytes()).await.unwrap();
    client.write_all(body.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    client.read_to_end(&mut response).await.unwrap();
    let end = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status =
        String::from_utf8_lossy(&response[..response.iter().position(|&b| b == b'\r').unwrap()])
            .into_owned();
    (status, response.split_off(end + 4))
}

#[tokio::test]
async fn an_error_does_not_send_back_what_the_client_sent() {
    let session = common::SessionBuilder::new().build();
    let session_id = session.id();
    let app = create_pjs_router().with_state(common::create_test_app_state_with_session(session));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve_with_limits(
        listener,
        app,
        ConnectionLimits::default(),
        ShutdownConfig::default(),
    ));

    let streams = format!("/pjs/sessions/{session_id}/streams");
    let frames = format!("{streams}/{}/generate-frames", StreamId::new());
    // Two bytes each, so the cut falls between characters.
    let long = "é".repeat(4 * 1024 * 1024);
    let timeout = format!(r#"{{"timeout_seconds":"{long}"}}"#);
    let threshold = format!(r#"{{"priority_threshold":"{long}"}}"#);
    let field = format!(r#"{{"{long}":1}}"#);
    let segment = "a".repeat(32 * 1024);
    for (case, method, uri, body) in [
        ("session value", "POST", "/pjs/sessions", timeout.as_str()),
        ("stream field", "POST", streams.as_str(), field.as_str()),
        ("frames value", "POST", frames.as_str(), threshold.as_str()),
        (
            "state",
            "GET",
            &format!("/pjs/sessions/search?state={segment}"),
            "",
        ),
        (
            "sort field",
            "GET",
            &format!("/pjs/sessions/search?sort_by={segment}"),
            "",
        ),
        (
            "sort order",
            "GET",
            &format!("/pjs/sessions/search?sort_order={segment}"),
            "",
        ),
        ("session id", "GET", &format!("/pjs/sessions/{segment}"), ""),
        ("stream id", "GET", &format!("{streams}/{segment}"), ""),
    ] {
        let (status, body) = exchange(addr, method, uri, body).await;

        assert!(status.starts_with("HTTP/1.0 400"), "{case}: {status}");
        assert!(body.len() < 1024, "{case}: {} bytes", body.len());
        let envelope: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let error = envelope["error"].as_str().unwrap();
        assert!(error.starts_with("Invalid "), "{case}: {error}");
        assert!(error.ends_with("..."), "{case}: {error}");
    }
}
