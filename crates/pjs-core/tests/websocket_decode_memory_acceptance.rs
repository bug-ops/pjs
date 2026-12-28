//! Memory of the WebSocket frames being decoded is bounded, however many
//! connections send large ones at once.
//!
//! Counts live heap bytes with its own allocator, so it cannot be built together
//! with the `mimalloc` feature, which registers another one.

#![cfg(all(feature = "websocket-server", not(feature = "mimalloc")))]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures::{SinkExt, StreamExt};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, server::create_websocket_router,
};
use pjson_rs::security::RateLimitConfig;
use pjson_rs_domain::MAX_DESERIALIZE_BYTES;
use serde_json::Value;
use tokio::{net::TcpListener, task::JoinSet, time::timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[path = "common/counting_alloc.rs"]
mod counting_alloc;

use counting_alloc::{MEASURING, peak_above, start_peak};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const NIL: &str = "00000000-0000-0000-0000-000000000000";

async fn spawn_server() -> SocketAddr {
    let limits = RateLimitConfig {
        max_requests_per_window: 100_000,
        max_messages_per_second: 100_000,
        burst_allowance: 100_000,
        max_connections_per_ip: 1_000,
        ..RateLimitConfig::default()
    };
    let transport = Arc::new(AxumWebSocketTransport::with_rate_limit_config(limits));
    let app = create_websocket_router().with_state(transport);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        axum::serve(listener, service).await
    });
    addr
}

async fn connect(addr: SocketAddr) -> Socket {
    connect_async(format!("ws://{addr}/ws")).await.unwrap().0
}

async fn reply(socket: &mut Socket) -> Value {
    let message = timeout(Duration::from_secs(60), socket.next())
        .await
        .expect("the server answers")
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

/// Where the `type` of a message stands: before or after its `data`, which the
/// decoder then has to buffer.
#[derive(Debug, Clone, Copy)]
enum KeyOrder {
    TypeFirst,
    DataFirst,
}

/// A `StreamInit` of the document written in `data`, with `client_fps`.
fn stream_init(order: KeyOrder, session_id: &str, data: &str, client_fps: &str) -> String {
    let body = format!(
        r#"{{"session_id":"{session_id}","data":{data},"options":{{"max_frame_size":65536,"client_fps":{client_fps},"priority_mapping":null}}}}"#
    );
    match order {
        KeyOrder::TypeFirst => format!(r#"{{"type":"StreamInit","data":{body}}}"#),
        KeyOrder::DataFirst => format!(r#"{{"data":{body},"type":"StreamInit"}}"#),
    }
}

/// Just under 1 MiB of one-entry objects nested 60 deep, which decode to over
/// 100 times their size.
fn nested_data() -> String {
    let chain = format!("{}1{}", r#"{"a":"#.repeat(60), "}".repeat(60));
    format!("[{}]", vec![chain; 2_800].join(","))
}

/// Without a bound each of the 16 frames is decoded on a worker of its own and
/// takes over 100 MiB; a frame of this size takes a quarter of the permits, so
/// at most four are decoded at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 16)]
async fn peak_heap_of_concurrent_large_frames_is_bounded() {
    let _measuring = MEASURING.lock().await;
    let addr = spawn_server().await;
    let data = nested_data();
    let frames: Vec<String> = [KeyOrder::TypeFirst, KeyOrder::DataFirst]
        .into_iter()
        .cycle()
        .take(16)
        // The nil id is refused after decoding, so that nothing is retained.
        .map(|order| stream_init(order, NIL, &data, "null"))
        .collect();
    let mut clients = Vec::new();
    for _ in &frames {
        clients.push(connect(addr).await);
    }
    let baseline = start_peak();

    let mut running = JoinSet::new();
    for (mut socket, frame) in clients.into_iter().zip(frames) {
        running.spawn(async move {
            socket.send(Message::Text(frame.into())).await.unwrap();
            reply(&mut socket).await
        });
    }
    let replies = running.join_all().await;
    let peak = peak_above(baseline);

    for reply in replies {
        assert_eq!(reply["data"]["error"], "nil session id is not allowed");
    }
    // Four documents, and slack for the old allocation of a growing container
    // and for the frames themselves.
    let bound = 5 * MAX_DESERIALIZE_BYTES;
    assert!(peak < bound, "{peak} bytes, above {bound}");
}

#[tokio::test]
async fn large_frames_are_streamed_in_either_key_order() {
    let _measuring = MEASURING.lock().await;
    let addr = spawn_server().await;
    let data = format!("[{}]", vec![r#"{"a":1}"#; 5_000].join(","));

    for (order, id) in [
        (KeyOrder::TypeFirst, "550e8400-e29b-41d4-a716-446655440001"),
        (KeyOrder::DataFirst, "550e8400-e29b-41d4-a716-446655440002"),
    ] {
        let mut socket = connect(addr).await;
        let frame = stream_init(order, id, &data, "null");
        socket.send(Message::Text(frame.into())).await.unwrap();

        let answer = reply(&mut socket).await;

        assert_eq!(answer["type"], "StreamFrame", "{order:?}: {answer}");
        assert_eq!(answer["data"]["session_id"], id, "{order:?}");
    }
}

#[tokio::test]
async fn large_undecodable_frames_are_refused() {
    let _measuring = MEASURING.lock().await;
    let mut socket = connect(spawn_server().await).await;
    let data = format!("[{}]", vec!["1"; 5_000].join(","));
    let invalid_option = stream_init(KeyOrder::DataFirst, NIL, &data, "0");
    let truncated = invalid_option[..invalid_option.len() - 1].to_owned();

    for (frame, error) in [
        (truncated, "malformed message"),
        (
            invalid_option,
            "invalid stream option: client_fps must be a positive integer",
        ),
    ] {
        socket.send(Message::Text(frame.into())).await.unwrap();

        let answer = reply(&mut socket).await;

        assert_eq!(answer["data"]["code"], 400, "{answer}");
        assert_eq!(answer["data"]["error"], error);
    }
}
