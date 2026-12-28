//! #1036: the `GET frames` handler encodes a large response on the blocking
//! pool, not on the async worker.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

#[expect(dead_code, reason = "only `call` of the shared helpers is used here")]
mod batch25_support;

use std::sync::{Arc, mpsc};
use std::time::Duration;

use axum::http::StatusCode;
use batch25_support::call;
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::axum_adapter::{PjsAppState, create_pjs_router},
};
use serde_json::{Map, Value, json};

/// Holds the only blocking thread, so a response that goes to the blocking pool
/// cannot finish, while one encoded inline can.
#[test]
fn only_a_large_frames_page_is_encoded_on_the_blocking_pool() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .expect("runtime");

    runtime.block_on(async {
        for (keys, inline) in [(10, true), (450, false)] {
            let state = PjsAppState::new(
                Arc::new(GatInMemoryStreamRepository::new()),
                Arc::new(InMemoryEventPublisher::new()),
            );
            let router = create_pjs_router().with_state(state);
            let (_, session) = call(&router, None, "POST", "/pjs/sessions", Some(json!({}))).await;
            let streams = format!(
                "/pjs/sessions/{}/streams",
                session["session_id"].as_str().expect("session_id")
            );
            let data: Map<_, _> = (0..keys)
                .map(|i| (format!("k{i:03}"), Value::from(1)))
                .collect();
            let body = Some(json!({ "data": data }));
            let (_, stream) = call(&router, None, "POST", &streams, body).await;
            let uri = format!(
                "{streams}/{}",
                stream["stream_id"].as_str().expect("stream_id")
            );
            call(&router, None, "POST", &format!("{uri}/start"), None).await;
            let generate = format!("{uri}/generate-frames");
            let (status, generated) = call(&router, None, "POST", &generate, Some(json!({}))).await;
            assert_eq!(status, StatusCode::OK, "{generated}");

            let (release, held) = mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());
            let response = tokio::spawn({
                let (router, uri) = (router.clone(), format!("{uri}/frames"));
                async move { call(&router, None, "GET", &uri, None).await }
            });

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
            let (status, page) = response.await.expect("response");
            assert_eq!(status, StatusCode::OK, "{page}");
            assert_eq!(page["frames"], generated["frames"]);
            assert_eq!(page["total_count"], generated["frame_count"]);
        }
    });
}
