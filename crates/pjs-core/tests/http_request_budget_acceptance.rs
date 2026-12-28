//! The bytes of the request bodies being received are bounded, however many
//! clients send them and whatever length they declare.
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
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    num::NonZeroUsize,
    sync::Arc,
    time::Duration,
};

use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, header},
};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{ConnectionLimits, PjsAppState, ShutdownConfig, create_pjs_router, serve_with_limits},
};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        TcpListener, TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    task::JoinHandle,
    time::{sleep, timeout},
};
use tower::ServiceExt;

#[path = "common/counting_alloc.rs"]
mod counting_alloc;

use counting_alloc::{MEASURING, live, peak_above, start_peak};

const MIB: usize = 1024 * 1024;
/// What the connections may take besides the budget.
const SLACK: usize = 16 * MIB;
/// How long a request that is neither answered nor refused is waited for.
const PENDING: Duration = Duration::from_millis(500);

/// Whether the server limits what one client may hold of the budget.
#[derive(Clone, Copy)]
enum Clients {
    Limited,
    Unlimited,
}

struct Server {
    addr: SocketAddr,
    /// The same server on ::1.
    other_addr: SocketAddr,
    /// `/pjs/sessions/{id}/streams`
    streams: String,
}

/// A server that receives at most `budget` bytes of bodies, with one session.
/// It is reached from 127.0.0.1.
async fn server(budget: usize, clients: Clients) -> Server {
    let mut state = PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    )
    .with_max_request_bytes(NonZeroUsize::new(budget).unwrap());
    if let Clients::Unlimited = clients {
        state = state.with_client_budget_divisor(NonZeroUsize::MIN);
    }
    let router = create_pjs_router().with_state(state);

    let request = Request::post("/pjs/sessions")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let session: Value = serde_json::from_slice(&body).unwrap();
    let streams = format!(
        "/pjs/sessions/{}/streams",
        session["session_id"].as_str().unwrap()
    );

    // One listener per address family, because `[::]` takes no IPv4 on Windows.
    let [addr, other_addr] = [
        IpAddr::from(Ipv4Addr::LOCALHOST),
        IpAddr::from(Ipv6Addr::LOCALHOST),
    ]
    .map(|ip| {
        let listener = std::net::TcpListener::bind((ip, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve_with_limits(
            TcpListener::from_std(listener).unwrap(),
            router.clone(),
            ConnectionLimits::default(),
            ShutdownConfig::default(),
        ));
        addr
    });
    Server {
        addr,
        other_addr,
        streams,
    }
}

/// A stream creation of about `len` bytes.
fn stream_body(len: usize) -> Bytes {
    format!(r#"{{"data":{{"text":"{}"}}}}"#, "x".repeat(len)).into()
}

/// What [`Upload::answer`] returns for a connection reset before the response.
const RESET: &str = "reset";

/// Whether `head` refuses an upload with `status`. Windows may discard a response
/// when the server closes while the client still sends, and reset instead.
fn refuses(head: &str, status: u16) -> bool {
    head.starts_with(&format!("http/1.1 {status}")) || (cfg!(windows) && head == RESET)
}

/// An HTTP/1.1 upload; dropping it disconnects.
struct Upload {
    reader: OwnedReadHalf,
    writer: JoinHandle<OwnedWriteHalf>,
}

impl Drop for Upload {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

impl Upload {
    /// The lowercased head of the response, if one comes within `wait`.
    async fn answer(&mut self, wait: Duration) -> Option<String> {
        let mut head = Vec::new();
        let read = async {
            while !head.windows(4).any(|end| end == b"\r\n\r\n") {
                match self.reader.read_buf(&mut head).await {
                    Ok(read) => assert_ne!(read, 0),
                    Err(error) => {
                        assert!(
                            matches!(
                                error.kind(),
                                ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset
                            ),
                            "{error}"
                        );
                        return false;
                    }
                }
            }
            true
        };
        Some(if timeout(wait, read).await.ok()? {
            String::from_utf8_lossy(&head).to_lowercase()
        } else {
            RESET.to_string()
        })
    }
}

impl Server {
    /// Declares the whole of `body` and sends its first `sent` bytes.
    async fn upload(&self, body: &Bytes, sent: usize) -> Upload {
        let (reader, mut writer) = TcpStream::connect(self.addr).await.unwrap().into_split();
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: test\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n",
            self.streams,
            body.len()
        );
        let part = body.slice(..sent);
        let writer = tokio::spawn(async move {
            // The server cuts a refused upload off, so a write may fail.
            if writer.write_all(head.as_bytes()).await.is_ok() {
                writer.write_all(&part).await.ok();
            }
            writer
        });
        Upload { reader, writer }
    }

    /// Waits until a whole `body` is accepted.
    async fn accepts(&self, body: &Bytes) {
        let accepted = async {
            loop {
                let mut upload = self.upload(body, body.len()).await;
                let head = upload.answer(Duration::from_secs(10)).await.unwrap();
                if head.starts_with("http/1.1 200") {
                    return;
                }
                sleep(Duration::from_millis(100)).await;
            }
        };
        timeout(Duration::from_secs(30), accepted)
            .await
            .expect("disconnected clients return their share");
    }
}

#[tokio::test]
async fn bodies_being_received_hold_no_more_than_the_budget() {
    let _measuring = MEASURING.lock().await;
    let server = server(16 * MIB, Clients::Unlimited).await;
    let body = stream_body(8 * MIB);
    let baseline = start_peak();

    let mut uploads = Vec::new();
    let mut pending = 0;
    for _ in 0..32 {
        let mut upload = server.upload(&body, 7 * MIB).await;
        match upload.answer(PENDING).await {
            None => pending += 1,
            Some(head) => {
                assert!(refuses(&head, 503), "{head}");
                assert!(head == RESET || head.contains("retry-after: 60"), "{head}");
            }
        }
        uploads.push(upload);
    }

    // Each of 7 MiB is charged 8 MiB.
    assert_eq!(pending, 2);
    let held = live().saturating_sub(baseline);
    let peak = peak_above(baseline);
    assert!(
        held < 16 * MIB + SLACK,
        "{held} bytes held, {peak} at the peak"
    );
    let small = stream_body(64 * 1024);
    let mut refused = server.upload(&small, small.len()).await;
    let head = refused.answer(Duration::from_secs(10)).await.unwrap();
    assert!(refuses(&head, 503), "{head}");

    drop(uploads);
    server.accepts(&stream_body(MIB)).await;
}

#[tokio::test]
async fn a_declared_length_alone_holds_nothing() {
    let _measuring = MEASURING.lock().await;
    let server = server(4 * MIB, Clients::Unlimited).await;
    let declared = stream_body(8 * MIB);

    let mut uploads = Vec::new();
    for _ in 0..16 {
        uploads.push(server.upload(&declared, 10).await);
    }
    sleep(PENDING).await;

    let body = stream_body(MIB);
    let mut upload = server.upload(&body, body.len()).await;
    let head = upload.answer(Duration::from_secs(10)).await.unwrap();
    assert!(head.starts_with("http/1.1 200"), "{head}");
}

type H2Upload = (h2::client::ResponseFuture, h2::SendStream<Bytes>);

impl Server {
    /// The same server, reached from ::1.
    fn at_another_address(&self) -> Self {
        Self {
            addr: self.other_addr,
            other_addr: self.addr,
            streams: self.streams.clone(),
        }
    }

    async fn connect_h2(&self) -> h2::client::SendRequest<Bytes> {
        let tcp = TcpStream::connect(self.addr).await.unwrap();
        let (client, connection) = h2::client::handshake(tcp).await.unwrap();
        tokio::spawn(connection);
        client
    }

    /// Sends `body` of a stream creation, which ends it or leaves it open.
    async fn send_h2(
        &self,
        client: &h2::client::SendRequest<Bytes>,
        body: Bytes,
        end: bool,
    ) -> H2Upload {
        let request = Request::post(format!("http://{}{}", self.addr, self.streams))
            .header(header::CONTENT_TYPE, "application/json")
            .body(())
            .unwrap();
        let mut client = client.clone().ready().await.unwrap();
        let (response, mut upload) = client.send_request(request, false).unwrap();
        upload.send_data(body, end).unwrap();
        (response, upload)
    }

    /// Opens `count` uploads that stall after `part`, and returns those the
    /// server keeps waiting for; it refuses the others with 503.
    async fn stall_h2(
        &self,
        client: &h2::client::SendRequest<Bytes>,
        part: &Bytes,
        count: usize,
    ) -> Vec<H2Upload> {
        let mut pending = Vec::new();
        for _ in 0..count {
            let (mut response, upload) = self.send_h2(client, part.clone(), false).await;
            match timeout(PENDING, &mut response).await {
                Err(_) => pending.push((response, upload)),
                Ok(response) => {
                    let response = response.unwrap();
                    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                    assert_eq!(response.headers()[header::RETRY_AFTER], "60");
                }
            }
        }
        pending
    }
}

#[tokio::test]
async fn http2_streams_of_one_connection_share_the_budget() {
    let _measuring = MEASURING.lock().await;
    let server = server(4 * MIB, Clients::Unlimited).await;
    let client = server.connect_h2().await;
    let body = stream_body(2 * MIB);

    let pending = server
        .stall_h2(&client, &body.slice(..3 * MIB / 2), 8)
        .await;
    // Each of 1.5 MiB is charged 2 MiB.
    assert_eq!(pending.len(), 2);

    drop(pending);
    let accepted = async {
        loop {
            let (response, _upload) = server.send_h2(&client, stream_body(MIB), true).await;
            if response.await.unwrap().status() == StatusCode::OK {
                return;
            }
            sleep(Duration::from_millis(100)).await;
        }
    };
    timeout(Duration::from_secs(30), accepted)
        .await
        .expect("reset streams return their share");
}

#[tokio::test]
async fn one_client_cannot_use_up_the_budget_for_another() {
    let _measuring = MEASURING.lock().await;
    let server = server(32 * MIB, Clients::Limited).await;
    let client = server.connect_h2().await;
    let part = stream_body(2 * MIB).slice(..MIB + 1);

    let pending = server.stall_h2(&client, &part, 16).await;

    // Each is charged 2 MiB, and a quarter of the budget is 8 MiB.
    assert_eq!(pending.len(), 4);
    let other = server.at_another_address();
    let body = stream_body(4 * MIB);
    let mut upload = other.upload(&body, body.len()).await;
    let head = upload.answer(Duration::from_secs(30)).await.unwrap();
    assert!(head.starts_with("http/1.1 200"), "{head}");

    drop(pending);
    server.accepts(&stream_body(MIB)).await;
}

/// The body is read under the budget, and still up to the size limit only.
#[tokio::test]
async fn a_body_above_the_size_limit_is_still_413() {
    let _measuring = MEASURING.lock().await;
    let server = server(64 * MIB, Clients::Unlimited).await;
    let body = stream_body(11 * MIB);

    let mut upload = server.upload(&body, body.len()).await;

    let head = upload.answer(Duration::from_secs(30)).await.unwrap();
    assert!(refuses(&head, 413), "{head}");
}
