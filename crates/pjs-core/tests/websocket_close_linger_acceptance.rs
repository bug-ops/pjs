//! Acceptance tests for #815: after the server sends a Close frame it waits
//! briefly for the peer's Close before dropping the socket, so a client that is
//! still sending never loses the close code to a TCP reset. Covers the three
//! server-initiated close paths: 1008 from the connection loop (message
//! budget), 1008 before the loop (per-IP connection cap) and 1001 on shutdown.
//!
//! Each scenario repeats on fresh connections because the original failure was
//! a race (about one run in four).
#![cfg(all(feature = "websocket-server", feature = "websocket-client"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use pjson_rs::infrastructure::http::{
    ConnectionLimits, DrainTimeout, ShutdownConfig, ShutdownSignal, serve_with_limits,
};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, server::create_websocket_router,
};
use pjson_rs::security::RateLimitConfig;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const ROUNDS: usize = 30;
const BURST: usize = 400;

fn limits(max_connections_per_ip: usize) -> RateLimitConfig {
    RateLimitConfig {
        max_requests_per_window: 100_000,
        max_connections_per_ip,
        // No refill: the burst is rejected however slowly the server reads it.
        max_messages_per_second: 0,
        ..RateLimitConfig::default()
    }
}

async fn spawn_server(config: RateLimitConfig) -> SocketAddr {
    let transport = Arc::new(AxumWebSocketTransport::with_rate_limit_config(config));
    let app = create_websocket_router().with_state(transport);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    addr
}

async fn connect(addr: SocketAddr) -> Socket {
    connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("handshake")
        .0
}

/// Reads until the Close frame (its code), or `None` when the connection ends without one.
async fn close_code(
    mut ws: impl futures::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
) -> Option<u16> {
    timeout(Duration::from_secs(5), async {
        while let Some(message) = ws.next().await {
            match message {
                Ok(Message::Close(frame)) => return frame.map(|f| u16::from(f.code)),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    })
    .await
    .expect("the server must end the connection")
}

#[tokio::test]
async fn test_policy_close_from_the_connection_loop_reaches_a_client_that_keeps_sending() {
    let addr = spawn_server(limits(10)).await;

    for round in 0..ROUNDS {
        let mut ws = connect(addr).await;
        for _ in 0..BURST {
            if ws
                .send(Message::Ping(vec![b'p'; 100].into()))
                .await
                .is_err()
            {
                break;
            }
        }

        assert_eq!(close_code(&mut ws).await, Some(1008), "round {round}");
    }
}

#[tokio::test]
async fn test_policy_close_before_the_loop_reaches_a_client_that_sends_at_once() {
    let addr = spawn_server(limits(1)).await;
    let _held = connect(addr).await;

    for round in 0..ROUNDS {
        let mut ws = connect(addr).await;
        for _ in 0..BURST {
            if ws
                .send(Message::Ping(vec![b'p'; 100].into()))
                .await
                .is_err()
            {
                break;
            }
        }

        assert_eq!(close_code(&mut ws).await, Some(1008), "round {round}");
    }
}

#[tokio::test]
async fn test_going_away_close_on_shutdown_reaches_a_client_that_keeps_sending() {
    for round in 0..ROUNDS / 2 {
        let signal = ShutdownSignal::new();
        let transport = Arc::new(
            AxumWebSocketTransport::with_rate_limit_config(RateLimitConfig {
                max_messages_per_second: 100_000,
                burst_allowance: 100_000,
                ..limits(10)
            })
            .with_shutdown(signal.clone()),
        );
        let router = create_websocket_router().with_state(transport);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let config = ShutdownConfig {
            signal: signal.clone(),
            drain_timeout: DrainTimeout::try_from(Duration::from_secs(5)).expect("valid"),
        };
        let serve = tokio::spawn(serve_with_limits(
            listener,
            router,
            ConnectionLimits::default(),
            config,
        ));
        let (mut sink, stream) = connect(addr).await.split();
        let pinger = tokio::spawn(async move {
            while sink
                .send(Message::Ping(vec![b'p'; 100].into()))
                .await
                .is_ok()
            {
                tokio::task::yield_now().await;
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;

        signal.trigger();

        assert_eq!(close_code(stream).await, Some(1001), "round {round}");
        pinger.abort();
        serve.abort();
    }
}
