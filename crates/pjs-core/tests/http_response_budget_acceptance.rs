//! The bytes of the frame responses being sent are bounded, also with clients
//! that do not read them.
//!
//! Counts live heap bytes with its own allocator, so it cannot be built together
//! with the `mimalloc` feature, which registers another one.

#![cfg(all(feature = "http-server", not(feature = "mimalloc")))]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::{net::SocketAddr, num::NonZeroUsize, sync::Arc, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, header},
};
use pjson_rs::{
    application::queries::FramesResponse,
    domain::{
        ports::{FrameStoreGat, NoopDictionaryStore},
        value_objects::StreamId,
    },
    infrastructure::{
        adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore},
        http::{
            ConnectionLimits, PjsAppState, ShutdownConfig, create_pjs_router, serve_with_limits,
        },
    },
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, TcpStream},
    time::{sleep, timeout},
};
use tower::ServiceExt;

#[path = "common/counting_alloc.rs"]
mod counting_alloc;

use counting_alloc::{MEASURING, live, peak_above, start_peak};

const BUDGET: usize = 32 * 1024 * 1024;
const TEXT_LEN: usize = 4 * 1024 * 1024;
const SLOW_CLIENTS: usize = 32;
/// Socket buffers of both ends, so that the kernel takes little of a response.
const SOCKET_BUFFER: u32 = 4 * 1024;
/// What the connections and the transport buffers may take besides the budget.
const SLACK: usize = 16 * 1024 * 1024;
/// What a connection may have written or copied, and so returned to the budget.
const SENT: usize = 512 * 1024;

struct Server {
    addr: SocketAddr,
    router: Router,
    store: Arc<InMemoryFrameStore>,
    /// `/pjs/sessions/{id}`
    session: String,
    /// `/pjs/sessions/{id}/streams/{id}`
    stream: String,
    stream_id: StreamId,
}

async fn post(router: &Router, uri: &str, body: Value) -> (Option<usize>, Bytes) {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    assert!(status.is_success(), "POST {uri}: {status}");
    let length = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .map(|value| value.to_str().unwrap().parse().unwrap());
    (
        length,
        to_bytes(response.into_body(), usize::MAX).await.unwrap(),
    )
}

async fn post_json(router: &Router, uri: &str, body: Value) -> Value {
    serde_json::from_slice(&post(router, uri, body).await.1).unwrap()
}

/// A server with one stream whose frames take about [`TEXT_LEN`] bytes.
async fn server() -> Server {
    let store = Arc::new(InMemoryFrameStore::new());
    let state = PjsAppState::with_stores(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&store),
    )
    .with_max_response_bytes(NonZeroUsize::new(BUDGET).unwrap());
    let router = create_pjs_router().with_state(state);

    let session = post_json(&router, "/pjs/sessions", json!({})).await;
    let session = format!("/pjs/sessions/{}", session["session_id"].as_str().unwrap());
    let data = json!({ "data": { "text": "x".repeat(TEXT_LEN) } });
    let created = post_json(&router, &format!("{session}/streams"), data).await;
    let stream_id = created["stream_id"].as_str().unwrap();
    let stream = format!("{session}/streams/{stream_id}");
    let stream_id = StreamId::from_string(stream_id).unwrap();
    post(&router, &format!("{stream}/start"), json!({})).await;
    let (length, generated) = post(&router, &format!("{stream}/generate-frames"), json!({})).await;
    assert_eq!(length, Some(generated.len()));
    assert!(generated.len() > TEXT_LEN);

    let socket = TcpSocket::new_v4().unwrap();
    socket.set_send_buffer_size(SOCKET_BUFFER).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1024).unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve_with_limits(
        listener,
        router.clone(),
        ConnectionLimits::default(),
        ShutdownConfig::default(),
    ));

    Server {
        addr,
        router,
        store,
        session,
        stream,
        stream_id,
    }
}

impl Server {
    async fn page(&self) -> FramesResponse {
        let page = self
            .store
            .get_frames(self.stream_id, None, None, None)
            .await
            .unwrap();
        FramesResponse {
            frames: page.frames,
            total_count: page.total_matching,
        }
    }

    /// Sends an HTTP/1.1 request and reads no more than the status of the
    /// response.
    async fn open(&self, path: &str) -> (TcpStream, StatusCode) {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(SOCKET_BUFFER).unwrap();
        let mut client = socket.connect(self.addr).await.unwrap();
        let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
        client.write_all(request.as_bytes()).await.unwrap();
        let mut status_line = [0; 12];
        timeout(Duration::from_secs(30), client.read_exact(&mut status_line))
            .await
            .expect("the server answers")
            .unwrap();
        let status = StatusCode::from_bytes(&status_line[9..]).unwrap();
        (client, status)
    }

    /// The status, the lowercased header block and the body of a response.
    async fn get(&self, path: &str) -> (StatusCode, String, Vec<u8>) {
        let (mut client, status) = self.open(path).await;
        let mut rest = Vec::new();
        client.read_to_end(&mut rest).await.unwrap();
        let end = rest.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&rest[..end]).to_lowercase();
        (status, headers, rest.split_off(end + 4))
    }

    /// An HTTP/2 request whose stream window is never refilled by itself.
    async fn open_h2(&self, path: &str) -> axum::http::Response<h2::RecvStream> {
        let tcp = TcpStream::connect(self.addr).await.unwrap();
        let (client, connection) = h2::client::Builder::new()
            .initial_window_size(1024)
            .handshake::<_, Bytes>(tcp)
            .await
            .unwrap();
        tokio::spawn(connection);
        let request = Request::get(format!("http://{}{path}", self.addr))
            .body(())
            .unwrap();
        let mut client = client.ready().await.unwrap();
        let (response, _) = client.send_request(request, true).unwrap();
        timeout(Duration::from_secs(30), response)
            .await
            .expect("the server answers")
            .unwrap()
    }
}

/// Opens [`SLOW_CLIENTS`] that stop after the status, and checks that what those
/// which get the page have not been sent fits the budget, as their heap does.
async fn hold_the_budget<C>(
    server: &Server,
    path: &str,
    open: impl AsyncFn(&Server, &str) -> (C, StatusCode),
) -> (Vec<C>, usize) {
    let body_len = serde_json::to_vec(&server.page().await).unwrap().len();
    let baseline = start_peak();
    let mut clients = Vec::new();
    let mut served = 0;
    for _ in 0..SLOW_CLIENTS {
        let (client, status) = open(server, path).await;
        match status {
            StatusCode::OK => served += 1,
            status => assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE),
        }
        clients.push(client);
    }
    sleep(Duration::from_millis(500)).await;

    assert!(
        served > 0 && served * (body_len - SENT) <= BUDGET,
        "{served} served"
    );
    let held = live().saturating_sub(baseline);
    let peak = peak_above(baseline);
    assert!(
        held < BUDGET + SLACK,
        "{held} bytes held, {peak} at the peak"
    );
    (clients, served)
}

/// Waits until `served` clients get the page at once again.
async fn budget_returns<C>(
    server: &Server,
    path: &str,
    served: usize,
    open: impl AsyncFn(&Server, &str) -> (C, StatusCode),
) {
    let all_served = async {
        loop {
            let mut clients = Vec::new();
            for _ in 0..served {
                let (client, status) = open(server, path).await;
                if status != StatusCode::OK {
                    break;
                }
                clients.push(client);
            }
            if clients.len() == served {
                return;
            }
            drop(clients);
            sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(30), all_served)
        .await
        .expect("disconnected clients return their share");
}

#[tokio::test]
async fn a_page_keeps_its_bytes_and_content_length() {
    let _measuring = MEASURING.lock().await;
    let server = server().await;
    let expected = serde_json::to_vec(&server.page().await).unwrap();

    let (status, headers, body) = server.get(&format!("{}/frames", server.stream)).await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        headers.contains("content-type: application/json"),
        "{headers}"
    );
    let length = format!("content-length: {}", expected.len());
    assert!(headers.contains(&length), "{headers}");
    assert_eq!(body, expected);
}

#[tokio::test]
async fn clients_that_do_not_read_hold_no_more_than_the_budget() {
    let _measuring = MEASURING.lock().await;
    let server = server().await;
    let path = format!("{}/frames", server.stream);
    let open = async |server: &Server, path: &str| server.open(path).await;

    let (clients, served) = hold_the_budget(&server, &path, open).await;

    let (status, headers, _) = server.get(&path).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(headers.contains("retry-after: 60"), "{headers}");
    let (status, ..) = server.get(&server.stream).await;
    assert_eq!(status, StatusCode::OK, "other routes are not affected");

    drop(clients);
    budget_returns(&server, &path, served, open).await;
}

#[tokio::test]
async fn http2_streams_that_are_not_read_hold_no_more_than_the_budget() {
    let _measuring = MEASURING.lock().await;
    let server = server().await;
    let path = format!("{}/frames", server.stream);
    let open = async |server: &Server, path: &str| {
        let response = server.open_h2(path).await;
        let status = response.status();
        (response, status)
    };

    let (clients, served) = hold_the_budget(&server, &path, open).await;

    let refused = server.open_h2(&path).await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()[header::RETRY_AFTER], "60");

    drop(clients);
    budget_returns(&server, &path, served, open).await;
}

#[tokio::test]
async fn a_slow_stream_reader_gets_the_whole_page_of_a_closed_session() {
    let _measuring = MEASURING.lock().await;
    let server = server().await;
    let mut expected = Vec::new();
    for frame in server.page().await.frames {
        expected.extend_from_slice(&sonic_rs::to_vec(&frame).unwrap());
        expected.push(b'\n');
    }
    let response = server
        .open_h2(&format!("{}/frames/stream", server.stream))
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    post(
        &server.router,
        &format!("{}/close", server.session),
        json!({}),
    )
    .await;

    assert!(server.page().await.frames.is_empty());
    let mut body = response.into_body();
    let mut received = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.unwrap();
        body.flow_control().release_capacity(chunk.len()).unwrap();
        received.extend_from_slice(&chunk);
    }
    assert_eq!(received, expected);
}
