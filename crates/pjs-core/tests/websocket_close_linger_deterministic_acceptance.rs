//! Deterministic acceptance tests for #815: after sending a Close frame the
//! server keeps reading (and discarding) the peer's frames until the peer
//! answers, instead of dropping the socket at once.
//!
//! A raw TCP client reads the server's Close and then keeps writing for
//! `WRITE_WINDOW`. Without the linger the server socket is already gone, so a
//! write fails with a broken pipe or a reset within that window. With it every
//! write succeeds and the connection then ends cleanly (EOF, no reset) once the
//! client answers the Close. Unlike a race on how much data is still unread,
//! the outcome does not depend on timing: the writes are paced well below the
//! linger's 256-frame and 1 s bounds.
//!
//! Covers the three server-initiated close paths: 1008 from the connection
//! loop (message budget), 1008 before the loop (per-IP connection cap) and
//! 1001 on shutdown.
#![cfg(all(feature = "websocket-server", feature = "websocket-client"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use pjson_rs::infrastructure::http::{
    ConnectionLimits, DrainTimeout, ShutdownConfig, ShutdownSignal, serve_with_limits,
};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, server::create_websocket_router,
};
use pjson_rs::security::RateLimitConfig;

const WRITE_WINDOW: Duration = Duration::from_millis(200);
const WRITE_PACE: Duration = Duration::from_millis(5);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const BURST: usize = 60;

const OPCODE_CLOSE: u8 = 0x8;
const OPCODE_PING: u8 = 0x9;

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

/// Opens a TCP connection and completes the WebSocket upgrade by hand, reading
/// the response byte by byte so no frame that follows it is consumed.
async fn connect(addr: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send upgrade request");
    let mut response = Vec::new();
    timeout(IO_TIMEOUT, async {
        while !response.ends_with(b"\r\n\r\n") {
            response.push(stream.read_u8().await.expect("upgrade response"));
        }
    })
    .await
    .expect("upgrade response in time");
    assert!(
        response.starts_with(b"HTTP/1.1 101"),
        "upgrade refused: {}",
        String::from_utf8_lossy(&response)
    );
    stream
}

/// A masked client frame; the all-zero mask key leaves the payload unchanged.
fn client_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let len = u8::try_from(payload.len()).expect("control payload fits one byte");
    let mut frame = vec![0x80 | opcode, 0x80 | len, 0, 0, 0, 0];
    frame.extend_from_slice(payload);
    frame
}

/// Reads server frames until a Close and returns its status code.
async fn read_close_code(stream: &mut TcpStream) -> u16 {
    timeout(IO_TIMEOUT, async {
        loop {
            let opcode = stream.read_u8().await.expect("frame header") & 0x0f;
            let len = match stream.read_u8().await.expect("frame length") & 0x7f {
                126 => usize::from(stream.read_u16().await.expect("extended length")),
                127 => panic!("unexpected 64-bit frame length"),
                len => usize::from(len),
            };
            let mut payload = vec![0; len];
            stream.read_exact(&mut payload).await.expect("payload");
            if opcode == OPCODE_CLOSE {
                return u16::from_be_bytes([payload[0], payload[1]]);
            }
        }
    })
    .await
    .expect("the server must send a Close frame")
}

/// After the server's Close: keep writing for `WRITE_WINDOW`, every write must
/// succeed, then answer the Close and expect a clean end of stream.
async fn assert_server_keeps_reading(stream: &mut TcpStream) {
    let ping = client_frame(OPCODE_PING, b"");
    let deadline = tokio::time::Instant::now() + WRITE_WINDOW;
    while tokio::time::Instant::now() < deadline {
        stream
            .write_all(&ping)
            .await
            .expect("the server dropped the socket while the client was still writing");
        tokio::time::sleep(WRITE_PACE).await;
    }

    stream
        .write_all(&client_frame(OPCODE_CLOSE, &1000_u16.to_be_bytes()))
        .await
        .expect("answer the Close");
    let mut rest = Vec::new();
    timeout(IO_TIMEOUT, stream.read_to_end(&mut rest))
        .await
        .expect("the server must end the connection")
        .expect("the connection must end without a reset");
}

#[tokio::test]
async fn test_policy_close_from_the_connection_loop_keeps_reading_the_peer() {
    let addr = spawn_server(limits(10)).await;
    let mut stream = connect(addr).await;
    let burst = client_frame(OPCODE_PING, &[b'p'; 100]).repeat(BURST);
    // The server may close mid-burst; whether the write completes is not under test.
    let _ = stream.write_all(&burst).await;

    assert_eq!(read_close_code(&mut stream).await, 1008);
    assert_server_keeps_reading(&mut stream).await;
}

#[tokio::test]
async fn test_policy_close_before_the_loop_keeps_reading_the_peer() {
    let addr = spawn_server(limits(1)).await;
    let _held = connect(addr).await;
    let mut stream = connect(addr).await;

    assert_eq!(read_close_code(&mut stream).await, 1008);
    assert_server_keeps_reading(&mut stream).await;
}

#[tokio::test]
async fn test_going_away_close_on_shutdown_keeps_reading_the_peer() {
    let signal = ShutdownSignal::new();
    let transport = Arc::new(
        AxumWebSocketTransport::with_rate_limit_config(limits(10)).with_shutdown(signal.clone()),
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
    let mut stream = connect(addr).await;
    tokio::time::sleep(Duration::from_millis(20)).await;

    signal.trigger();

    assert_eq!(read_close_code(&mut stream).await, 1001);
    assert_server_keeps_reading(&mut stream).await;
    serve.abort();
}
