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

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    num::NonZeroUsize,
    sync::Arc,
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, header},
};
use h2::client::SendRequest;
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
#[cfg(feature = "compression")]
use pjson_rs::{
    compression::zstd::{MAX_DICT_SIZE, N_TRAIN, ZstdDictCompressor},
    domain::{ports::dictionary_store::DictionaryStore, value_objects::SessionId},
    infrastructure::repositories::InMemoryDictionaryStore,
    security::CompressionBombDetector,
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

/// Whether the server limits what one client may hold of the budget.
#[derive(Clone, Copy)]
enum Clients {
    Limited,
    Unlimited,
}

/// Clients of a served router.
#[derive(Clone, Copy)]
struct Client(SocketAddr);

/// Serves `router` with little room in the socket buffers, to a client on
/// 127.0.0.1 and one on ::1.
fn serve(router: Router) -> [Client; 2] {
    // One listener per address family, because `[::]` takes no IPv4 on Windows.
    [
        (TcpSocket::new_v4(), IpAddr::from(Ipv4Addr::LOCALHOST)),
        (TcpSocket::new_v6(), IpAddr::from(Ipv6Addr::LOCALHOST)),
    ]
    .map(|(socket, ip)| {
        let socket = socket.unwrap();
        socket.set_send_buffer_size(SOCKET_BUFFER).unwrap();
        socket.bind(SocketAddr::new(ip, 0)).unwrap();
        let listener = socket.listen(1024).unwrap();
        let client = Client(listener.local_addr().unwrap());
        tokio::spawn(serve_with_limits(
            listener,
            router.clone(),
            ConnectionLimits::default(),
            ShutdownConfig::default(),
        ));
        client
    })
}

struct Server {
    client: Client,
    /// A client of the same server at another address.
    other: Client,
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
async fn server(clients: Clients) -> Server {
    let store = Arc::new(InMemoryFrameStore::new());
    let mut state = PjsAppState::with_stores(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
        Arc::new(NoopDictionaryStore),
        Arc::clone(&store),
    )
    .with_max_response_bytes(NonZeroUsize::new(BUDGET).unwrap());
    if let Clients::Unlimited = clients {
        state = state.with_client_budget_divisor(NonZeroUsize::MIN);
    }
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

    let [client, other] = serve(router.clone());
    Server {
        client,
        other,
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
}

impl Client {
    /// Sends an HTTP/1.1 request and reads no more than the status of the
    /// response.
    async fn open(&self, path: &str) -> (TcpStream, StatusCode) {
        let socket = match self.0 {
            SocketAddr::V4(_) => TcpSocket::new_v4(),
            SocketAddr::V6(_) => TcpSocket::new_v6(),
        }
        .unwrap();
        socket.set_recv_buffer_size(SOCKET_BUFFER).unwrap();
        let mut client = socket.connect(self.0).await.unwrap();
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

    /// An HTTP/2 connection whose stream windows are never refilled by
    /// themselves.
    async fn connect_h2(&self) -> SendRequest<Bytes> {
        let tcp = TcpStream::connect(self.0).await.unwrap();
        // Small frames would otherwise wait for delayed acknowledgements.
        tcp.set_nodelay(true).unwrap();
        let (client, connection) = h2::client::Builder::new()
            .initial_window_size(1024)
            .initial_connection_window_size(16 * 1024 * 1024)
            .handshake::<_, Bytes>(tcp)
            .await
            .unwrap();
        tokio::spawn(connection);
        client
    }

    async fn send_h2(
        &self,
        client: &SendRequest<Bytes>,
        path: &str,
    ) -> axum::http::Response<h2::RecvStream> {
        let request = Request::get(format!("http://{}{path}", self.0))
            .body(())
            .unwrap();
        let mut client = client.clone().ready().await.unwrap();
        let (response, _) = client.send_request(request, true).unwrap();
        timeout(Duration::from_secs(30), response)
            .await
            .expect("the server answers")
            .unwrap()
    }

    /// [`Self::send_h2`] over a connection of its own.
    async fn open_h2(&self, path: &str) -> axum::http::Response<h2::RecvStream> {
        self.send_h2(&self.connect_h2().await, path).await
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
    let server = server(Clients::Unlimited).await;
    let expected = serde_json::to_vec(&server.page().await).unwrap();

    let (status, headers, body) = server
        .client
        .get(&format!("{}/frames", server.stream))
        .await;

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
    let server = server(Clients::Unlimited).await;
    let path = format!("{}/frames", server.stream);
    let open = async |server: &Server, path: &str| server.client.open(path).await;

    let (clients, served) = hold_the_budget(&server, &path, open).await;

    let (status, headers, _) = server.client.get(&path).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(headers.contains("retry-after: 60"), "{headers}");
    let (status, ..) = server.client.get(&server.stream).await;
    assert_eq!(status, StatusCode::OK, "other routes are not affected");

    drop(clients);
    budget_returns(&server, &path, served, open).await;
}

#[tokio::test]
async fn http2_streams_that_are_not_read_hold_no_more_than_the_budget() {
    let _measuring = MEASURING.lock().await;
    let server = server(Clients::Unlimited).await;
    let path = format!("{}/frames", server.stream);
    let open = async |server: &Server, path: &str| {
        let response = server.client.open_h2(path).await;
        let status = response.status();
        (response, status)
    };

    let (clients, served) = hold_the_budget(&server, &path, open).await;

    let refused = server.client.open_h2(&path).await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()[header::RETRY_AFTER], "60");

    drop(clients);
    budget_returns(&server, &path, served, open).await;
}

#[tokio::test]
async fn a_slow_stream_reader_gets_the_whole_page_of_a_closed_session() {
    let _measuring = MEASURING.lock().await;
    let server = server(Clients::Unlimited).await;
    let mut expected = Vec::new();
    for frame in server.page().await.frames {
        expected.extend_from_slice(&sonic_rs::to_vec(&frame).unwrap());
        expected.push(b'\n');
    }
    let response = server
        .client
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

const LIST_BUDGET: usize = 1024 * 1024;
/// Sessions of a list page.
const LISTED: usize = 100;

/// A server with a budget of `budget` bytes and [`LISTED`] sessions that have
/// long client texts, the URI of one of them, and their list and search URIs.
async fn session_list_server(budget: usize) -> (Client, [String; 3]) {
    let state = PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    )
    .with_max_response_bytes(NonZeroUsize::new(budget).unwrap());
    let router = create_pjs_router().with_state(state);
    let text = "x".repeat(4096);
    let mut session = String::new();
    for _ in 0..LISTED {
        let request = Request::post("/pjs/sessions")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::USER_AGENT, &text)
            .body(Body::from(json!({ "client_info": text }).to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let created: Value = serde_json::from_slice(&body).unwrap();
        session = format!("/pjs/sessions/{}", created["session_id"].as_str().unwrap());
    }
    let uris = [
        format!("/pjs/sessions?limit={LISTED}"),
        format!("/pjs/sessions/search?limit={LISTED}"),
        session,
    ];
    (serve(router)[0], uris)
}

#[tokio::test]
async fn unread_session_lists_hold_no_more_than_the_budget() {
    let _measuring = MEASURING.lock().await;
    let (client, [list, search, _]) = session_list_server(LIST_BUDGET).await;

    let (status, headers, body) = client.get(&list).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.contains(&format!("content-length: {}", body.len())));
    assert!(headers.contains("content-type: application/json"));
    let listed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed["sessions"].as_array().unwrap().len(), LISTED);

    let baseline = start_peak();
    // One connection: the server accepts only so many from one address.
    let connection = client.connect_h2().await;
    let mut unread = Vec::new();
    for _ in 0..4 * SLOW_CLIENTS {
        let response = client.send_h2(&connection, &list).await;
        match response.status() {
            StatusCode::OK => unread.push(response),
            status => {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                // Read, or the client gives up on a connection with many small
                // unread frames.
                let mut body = response.into_body();
                while let Some(chunk) = body.data().await {
                    chunk.unwrap();
                }
            }
        }
    }
    assert!(
        !unread.is_empty() && unread.len() * body.len() <= LIST_BUDGET,
        "{} served",
        unread.len()
    );
    let held = live().saturating_sub(baseline);
    let peak = peak_above(baseline);
    assert!(
        held < LIST_BUDGET + SLACK,
        "{held} bytes held, {peak} at the peak"
    );
    let refused = client.send_h2(&connection, &search).await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused.headers()[header::RETRY_AFTER], "60");

    drop((unread, connection));
    let served_again = async {
        while client.get(&search).await.0 != StatusCode::OK {
            sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(30), served_again)
        .await
        .expect("reset streams return their share");
}

#[tokio::test]
async fn every_session_query_is_charged_to_the_budget() {
    let _measuring = MEASURING.lock().await;
    let (client, uris) = session_list_server(1).await;

    for uri in uris {
        let (status, headers, _) = client.get(&uri).await;

        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert!(headers.contains("retry-after: 60"), "{headers}");
    }
}

#[tokio::test]
async fn one_client_cannot_use_up_the_budget_for_another() {
    let _measuring = MEASURING.lock().await;
    let server = server(Clients::Limited).await;
    let path = format!("{}/frames", server.stream);
    let client = server.client;
    let connection = client.connect_h2().await;

    let mut unread = Vec::new();
    for _ in 0..20 {
        let response = client.send_h2(&connection, &path).await;
        if response.status() == StatusCode::OK {
            unread.push(response);
        }
    }

    // A quarter of the budget holds one page of this size.
    assert_eq!(unread.len(), 1);
    let (status, _, body) = server.other.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.len() > TEXT_LEN);
}

#[cfg(feature = "compression")]
#[tokio::test]
async fn the_session_dictionary_is_charged_to_the_budget() {
    let _measuring = MEASURING.lock().await;
    let store = Arc::new(InMemoryDictionaryStore::new(
        Arc::new(CompressionBombDetector::default()),
        MAX_DICT_SIZE,
    ));
    let samples: Vec<Vec<u8>> = (0..N_TRAIN)
        .map(|i| format!(r#"{{"n":{i},"v":"x"}}"#).into_bytes())
        .collect();
    let dictionary = ZstdDictCompressor::train(&samples, MAX_DICT_SIZE).unwrap();
    for (budget, expected) in [
        (1, StatusCode::SERVICE_UNAVAILABLE),
        (LIST_BUDGET, StatusCode::OK),
    ] {
        let state = PjsAppState::with_dictionary_store(
            Arc::new(GatInMemoryStreamRepository::new()),
            Arc::new(InMemoryEventPublisher::new()),
            Arc::clone(&store) as Arc<dyn DictionaryStore>,
        )
        .with_max_response_bytes(NonZeroUsize::new(budget).unwrap());
        let router = create_pjs_router().with_state(state);
        let created = post_json(&router, "/pjs/sessions", json!({})).await;
        let session = created["session_id"].as_str().unwrap();
        store
            .register(SessionId::from_string(session).unwrap(), dictionary.clone())
            .unwrap();

        let path = format!("/pjs/sessions/{session}/dictionary");
        let (status, headers, body) = serve(router)[0].get(&path).await;

        assert_eq!(status, expected, "{headers}");
        if status == StatusCode::OK {
            assert_eq!(body, dictionary.as_bytes());
            assert!(headers.contains(&format!("content-length: {}", body.len())));
            assert!(headers.contains("content-type: application/zstd-dictionary"));
            assert!(headers.contains("cache-control: private, max-age=300"));
        } else {
            assert!(headers.contains("retry-after: 60"), "{headers}");
        }
    }
}
