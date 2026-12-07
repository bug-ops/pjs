//! The upgrade of `PjsWebSocketClient` end to end: header credential and TLS.
//! `connect` resolves only when the connection ends, so success is observed on
//! the server side or by a delivered stream.

#![cfg(all(feature = "websocket-server", feature = "websocket-client"))]

mod websocket_support;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::auth::{ApiKeyAuthLayer, ApiKeyConfig};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, ConnectError, CustomRoots, PjsWebSocketClient, SecretToken,
    StreamOptions, TrustRoots, UpgradeCredential, WsTicketLayer, WsTicketStore,
    create_websocket_router,
};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::{ServerConfig, crypto::aws_lc_rs, pki_types::PrivateKeyDer, version::TLS13};
use serde_json::json;
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;
use websocket_support::accept_pjs;

#[tokio::test]
async fn test_api_key_credential_passes_the_header_auth_and_streams() {
    let name = PrincipalName::new("alice").expect("name");
    let auth = ApiKeyAuthLayer::new(ApiKeyConfig::new([(name, "key-a")]).expect("keys"));
    let app = create_websocket_router()
        .layer(WsTicketLayer::with_header_auth(
            Arc::new(WsTicketStore::default()),
            auth,
        ))
        .with_state(Arc::new(AxumWebSocketTransport::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        let _ = axum::serve(listener, service).await;
    });

    let token = SecretToken::new("key-a".to_owned()).expect("token");
    let client = Arc::new(
        PjsWebSocketClient::new(format!("ws://{addr}/ws"))
            .expect("client")
            .with_credential(UpgradeCredential::ApiKey(token)),
    );
    let connection = tokio::spawn({
        let client = Arc::clone(&client);
        async move { client.connect().await }
    });
    let session = client
        .request_stream(json!({"a": 1}), StreamOptions::patch())
        .await
        .expect("queued");

    timeout(Duration::from_secs(5), async {
        while !client.is_stream_complete(session).await {
            assert!(!connection.is_finished(), "the upgrade was refused");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("stream completes");
}

#[tokio::test]
async fn test_wss_with_private_ca_completes_and_an_unknown_ca_is_a_tls_error() {
    let ca_key = KeyPair::generate().expect("key");
    let mut ca_params = CertificateParams::new(Vec::new()).expect("params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_pem = ca_params.self_signed(&ca_key).expect("ca").pem();
    let issuer = Issuer::new(ca_params, ca_key);
    let key = KeyPair::generate().expect("key");
    let cert = CertificateParams::new(vec!["localhost".to_owned()])
        .expect("params")
        .signed_by(&key, &issuer)
        .expect("leaf");

    let mut provider = aws_lc_rs::default_provider();
    provider.kx_groups = vec![aws_lc_rs::kx_group::X25519MLKEM768];
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&TLS13])
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        )
        .expect("config");
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!(
        "wss://localhost:{}/ws",
        listener.local_addr().expect("addr").port()
    );
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let Ok(tls) = acceptor.accept(tcp).await else {
                continue;
            };
            let mut socket = accept_pjs(tls).await.expect("upgrade");
            socket.close(None).await.expect("close");
            while futures::StreamExt::next(&mut socket).await.is_some() {}
        }
    });

    let trusting = |pem: &str| {
        PjsWebSocketClient::new(&url)
            .expect("client")
            .with_trust_roots(TrustRoots::Custom(
                CustomRoots::from_pem(pem.as_bytes()).expect("roots"),
            ))
    };
    timeout(Duration::from_secs(5), trusting(&ca_pem).connect())
        .await
        .expect("the server closes")
        .expect("clean connection over TLS");

    let other_key = KeyPair::generate().expect("key");
    let mut other = CertificateParams::new(Vec::new()).expect("params");
    other.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let other_pem = other.self_signed(&other_key).expect("ca").pem();
    let error = trusting(&other_pem)
        .connect()
        .await
        .expect_err("unknown issuer");
    let cause = std::error::Error::source(&error).and_then(|e| e.downcast_ref::<ConnectError>());
    assert!(
        matches!(cause, Some(ConnectError::TlsHandshake(_))),
        "{error:?}"
    );
}
