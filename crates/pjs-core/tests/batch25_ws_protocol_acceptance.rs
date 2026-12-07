//! Acceptance tests for #835 (`pjs.v1` subprotocol) and #884 (Close is echoed).
//! Uses only the pre-existing public API.

#![cfg(all(feature = "websocket-server", feature = "websocket-client"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures::{SinkExt, StreamExt};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, server::create_websocket_router,
};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        Error, Message,
        client::IntoClientRequest,
        handshake::client::Request,
        http::{HeaderValue, header::SEC_WEBSOCKET_PROTOCOL},
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};

async fn spawn_server() -> SocketAddr {
    let app = create_websocket_router().with_state(Arc::new(AxumWebSocketTransport::new()));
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

fn offering(addr: SocketAddr, protocols: &'static str) -> Request {
    let mut request = format!("ws://{addr}/ws")
        .into_client_request()
        .expect("request");
    request
        .headers_mut()
        .insert(SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static(protocols));
    request
}

#[tokio::test]
async fn test_upgrade_selects_pjs_v1() {
    let addr = spawn_server().await;

    let result = connect_async(offering(addr, "pjs.v9, pjs.v1")).await;

    let (_, response) = result.expect("the server selects an offered protocol");
    assert_eq!(
        response.headers().get(SEC_WEBSOCKET_PROTOCOL),
        Some(&HeaderValue::from_static("pjs.v1"))
    );
}

#[tokio::test]
async fn test_upgrade_offering_only_unsupported_versions_is_400() {
    let addr = spawn_server().await;

    let result = connect_async(offering(addr, "pjs.v9")).await;

    match result {
        Err(Error::Http(response)) => assert_eq!(response.status().as_u16(), 400),
        other => panic!(
            "expected HTTP 400, got {:?}",
            other.map(|(_, r)| r.status())
        ),
    }
}

#[tokio::test]
async fn test_client_close_is_echoed_before_the_connection_ends() {
    let addr = spawn_server().await;
    let (mut socket, _) = connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("a client without subprotocol is still accepted");

    socket
        .send(Message::Close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        })))
        .await
        .expect("send close");

    let reply = timeout(Duration::from_secs(5), async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(frame))) => break Ok(frame.map(|f| f.code)),
                Some(Ok(_)) => {}
                other => break Err(format!("{other:?}")),
            }
        }
    })
    .await
    .expect("server answers");
    assert_eq!(reply, Ok(Some(CloseCode::Normal)));
}
