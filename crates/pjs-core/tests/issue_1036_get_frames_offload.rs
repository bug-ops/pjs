//! #1036, #1055: `GET frames` and `GET frames/stream` encode large stored frames
//! on the blocking pool, not on the async worker.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

#[expect(dead_code, reason = "only `call` of the shared helpers is used here")]
mod batch25_support;

use std::sync::{Arc, mpsc};
use std::time::Duration;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use batch25_support::call;
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use serde_json::{Map, Value, json};
use tower::ServiceExt;

/// Creates a stream of `keys` values and generates its frames, returning the
/// stream URI and the generate response.
async fn generated_stream(router: &Router, keys: usize) -> (String, Value) {
    let (_, session) = call(router, None, "POST", "/pjs/sessions", Some(json!({}))).await;
    let streams = format!(
        "/pjs/sessions/{}/streams",
        session["session_id"].as_str().expect("session_id")
    );
    let data: Map<_, _> = (0..keys)
        .map(|i| (format!("k{i:03}"), Value::from(1)))
        .collect();
    let body = Some(json!({ "data": data }));
    let (_, stream) = call(router, None, "POST", &streams, body).await;
    let uri = format!(
        "{streams}/{}",
        stream["stream_id"].as_str().expect("stream_id")
    );
    call(router, None, "POST", &format!("{uri}/start"), None).await;
    let generate = format!("{uri}/generate-frames");
    let (status, generated) = call(router, None, "POST", &generate, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{generated}");
    (uri, generated)
}

async fn get_text(router: Router, uri: String) -> (StatusCode, String) {
    let request = Request::get(uri)
        .body(Body::empty())
        .expect("request builds");
    let response = router.oneshot(request).await.expect("responds");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    (
        status,
        String::from_utf8(body.to_vec()).expect("UTF-8 body"),
    )
}

/// Holds the only blocking thread while `GET {stream}{route}` runs for a stream
/// of 10 and of `large_keys` values: a response that goes to the blocking pool
/// cannot finish, one encoded inline can. `check` compares each body with the
/// generated frames.
fn assert_only_large_responses_are_offloaded(
    route: &str,
    large_keys: usize,
    check: impl Fn(&str, &Value),
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .expect("runtime");

    runtime.block_on(async {
        for (keys, inline) in [(10, true), (large_keys, false)] {
            let state = PjsAppState::new(
                Arc::new(GatInMemoryStreamRepository::new()),
                Arc::new(InMemoryEventPublisher::new()),
            );
            let router = create_pjs_router().with_state(state);
            let (uri, generated) = generated_stream(&router, keys).await;

            let (release, held) = mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());
            let response = tokio::spawn(get_text(router.clone(), format!("{uri}{route}")));

            let finished_inline = tokio::time::timeout(Duration::from_millis(500), async {
                while !response.is_finished() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .is_ok();
            assert_eq!(finished_inline, inline, "{keys} keys");

            release.send(()).expect("blocker waits");
            blocker.await.expect("blocker ends").expect("released");
            let (status, body) = response.await.expect("response");
            assert_eq!(status, StatusCode::OK, "{body}");
            check(&body, &generated);
        }
    });
}

#[test]
fn only_a_large_frames_page_is_encoded_on_the_blocking_pool() {
    assert_only_large_responses_are_offloaded("/frames", 450, |body, generated| {
        let page: Value = serde_json::from_str(body).expect("JSON page");
        assert_eq!(page["frames"], generated["frames"]);
        assert_eq!(page["total_count"], generated["frame_count"]);
    });
}

/// The streamed route encodes frame by frame, so one frame has to be large.
#[test]
fn only_a_large_streamed_frame_is_encoded_on_the_blocking_pool() {
    assert_only_large_responses_are_offloaded("/frames/stream", 2_000, |body, generated| {
        let frames: Vec<Value> = body
            .lines()
            .map(|line| serde_json::from_str(line).expect("JSON line"))
            .collect();
        assert_eq!(Value::from(frames), generated["frames"]);
    });
}
