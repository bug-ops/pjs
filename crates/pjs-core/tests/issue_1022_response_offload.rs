//! #1022: the `generate-frames` handler encodes a large response on the blocking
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
///
/// With 450 keys the source document stays below the offload limit, so planning
/// and committing run inline, and the frames, which repeat each key in the
/// skeleton and in its patch, are above it.
#[test]
fn only_a_large_response_is_encoded_on_the_blocking_pool() {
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

            let (release, held) = mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || held.recv());
            let response = tokio::spawn({
                let (router, uri) = (router.clone(), format!("{uri}/generate-frames"));
                async move { call(&router, None, "POST", &uri, Some(json!({}))).await }
            });

            // The commit precedes the encoding, so from here on only the
            // encoding can keep the response pending.
            tokio::time::timeout(Duration::from_secs(30), async {
                while call(&router, None, "GET", &uri, None).await.1["stream"]["state"]
                    != "Completed"
                {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the delivery commits");
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            assert_eq!(response.is_finished(), inline, "{keys} keys");

            release.send(()).expect("blocker waits");
            blocker.await.expect("blocker ends").expect("released");
            let (status, body) = response.await.expect("response");
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    });
}
