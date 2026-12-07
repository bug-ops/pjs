//! Acceptance tests for #827: header credentials from the Rust client and
//! single-use upgrade tickets for browsers.

#![cfg(all(feature = "websocket-server", feature = "websocket-client"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

#[expect(dead_code, reason = "this file uses only `call` of the shared helpers")]
mod batch25_support;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{Router, http::StatusCode};
use batch25_support::call;
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::{
    PjsWebSocketClient, SecretToken, UpgradeCredential, WsTicketLayer, WsTicketStore,
    create_ws_ticket_router,
    http::auth::{ApiKeyAuthLayer, ApiKeyConfig},
    websocket::{AxumWebSocketTransport, StreamOptions, server::create_websocket_router},
};
use serde_json::json;
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        Error,
        client::IntoClientRequest,
        http::{HeaderValue, header::SEC_WEBSOCKET_PROTOCOL},
    },
};

const LIMIT: Duration = Duration::from_secs(5);
const KEY: Option<(&str, &str)> = Some(("X-PJS-API-Key", "key-a"));

fn auth() -> ApiKeyAuthLayer {
    let name = PrincipalName::new("alice").expect("name");
    ApiKeyAuthLayer::new(ApiKeyConfig::new([(name, "key-a")]).expect("keys"))
}

/// Serves `/ws` behind tickets or header auth; returns the address and the issuance router.
async fn spawn_server() -> (SocketAddr, Router) {
    let store = Arc::new(WsTicketStore::default());
    let issuance = create_ws_ticket_router(Arc::clone(&store)).layer(auth());
    let app = create_websocket_router()
        .layer(WsTicketLayer::with_header_auth(store, auth()))
        .with_state(Arc::new(AxumWebSocketTransport::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    (addr, issuance)
}

/// Upgrades with a ticket; returns the selected subprotocol or the HTTP status.
async fn redeem(addr: SocketAddr, ticket: &str) -> Result<String, u16> {
    let mut request = format!("ws://{addr}/ws")
        .into_client_request()
        .expect("request");
    request.headers_mut().insert(
        SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_str(&format!("pjs.v1, pjs.ticket.{ticket}")).expect("header"),
    );
    let upgrade = timeout(LIMIT, connect_async(request))
        .await
        .expect("upgrade answers");
    match upgrade {
        Ok((_, response)) => Ok(response.headers()[SEC_WEBSOCKET_PROTOCOL]
            .to_str()
            .expect("ascii")
            .to_owned()),
        Err(Error::Http(response)) => Err(response.status().as_u16()),
        Err(other) => panic!("{other}"),
    }
}

#[tokio::test]
async fn test_ticket_is_accepted_once_and_never_echoed() {
    let (addr, issuance) = spawn_server().await;
    let (status, body) = call(&issuance, KEY, "POST", "/pjs/ws/tickets", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ticket = body["ticket"].as_str().expect("ticket");
    assert!(body["expires_in_seconds"].as_u64().is_some_and(|s| s <= 30));

    let (first, second) = tokio::join!(redeem(addr, ticket), redeem(addr, ticket));

    let mut outcomes = [first, second];
    outcomes.sort();
    assert_eq!(outcomes, [Ok("pjs.v1".to_owned()), Err(401)]);
}

#[tokio::test]
async fn test_ticket_quota_limits_an_authenticated_owner_but_not_anonymous() {
    let (_, issuance) = spawn_server().await;
    for _ in 0..8 {
        let (status, body) = call(&issuance, KEY, "POST", "/pjs/ws/tickets", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, _) = call(&issuance, KEY, "POST", "/pjs/ws/tickets", None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    let open = create_ws_ticket_router(Arc::new(WsTicketStore::default()));
    for i in 0..9 {
        let (status, body) = call(&open, None, "POST", "/pjs/ws/tickets", None).await;
        assert_eq!(status, StatusCode::OK, "ticket {i}: {body}");
    }
}

#[tokio::test]
async fn test_rust_client_credential_authenticates_the_upgrade() {
    let (addr, _) = spawn_server().await;
    let url = format!("ws://{addr}/ws");

    let anonymous = PjsWebSocketClient::new(&url).expect("client");
    let rejected = timeout(LIMIT, anonymous.connect()).await;
    assert!(matches!(rejected, Ok(Err(_))));

    let token = SecretToken::new("key-a".to_owned()).expect("token");
    assert!(!format!("{token:?}").contains("key-a"));
    let client = Arc::new(
        PjsWebSocketClient::new(&url)
            .expect("client")
            .with_credential(UpgradeCredential::ApiKey(token)),
    );
    // `connect` resolves only when the connection ends.
    let connection = tokio::spawn({
        let client = Arc::clone(&client);
        async move { client.connect().await }
    });

    timeout(LIMIT, async {
        let session = client
            .request_stream(json!({"id": 1}), StreamOptions::patch())
            .await
            .expect("request queued");
        while !client.is_stream_complete(session).await {
            assert!(!connection.is_finished(), "the upgrade was not accepted");
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the stream completes over the authenticated upgrade");
    connection.abort();
}

#[tokio::test]
async fn test_rust_client_refuses_a_credential_over_plaintext_to_a_remote_host() {
    let token = SecretToken::new("key-a".to_owned()).expect("token");
    // TEST-NET-1 never answers, so only a refusal before I/O returns in time.
    let client = PjsWebSocketClient::new("ws://192.0.2.1/ws")
        .expect("client")
        .with_credential(UpgradeCredential::Bearer(token));

    let result = timeout(Duration::from_secs(2), client.connect()).await;

    assert!(matches!(result, Ok(Err(_))));
}
