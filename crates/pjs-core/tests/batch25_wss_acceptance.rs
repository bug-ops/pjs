//! Acceptance tests for #826: `wss://` with TLS 1.3, `X25519MLKEM768` and
//! verified certificates. Needs the planned `rcgen` and `tokio-rustls`
//! dev-dependencies.

#![cfg(feature = "websocket-client")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt;
use pjson_rs::infrastructure::{
    ConnectTimeout, CustomRoots, KeyExchange, PjsWebSocketClient, SecretToken, TrustRoots,
    UpgradeCredential,
    websocket::{ConnectError, client::WebSocketClientConfig},
};
use rcgen::{
    BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, PKCS_ECDSA_P256_SHA256,
    PKCS_ML_DSA_44, PKCS_ML_DSA_65, PKCS_ML_DSA_87, SignatureAlgorithm,
};
use rustls::{
    AlertDescription, ServerConfig,
    crypto::{CryptoProvider, SupportedKxGroup, aws_lc_rs},
    pki_types::PrivateKeyDer,
    version::TLS13,
};
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::tungstenite::{
    handshake::server::{ErrorResponse, Request, Response},
    http::{HeaderValue, StatusCode, header::SEC_WEBSOCKET_PROTOCOL},
};

struct Ca {
    pem: String,
    issuer: Issuer<'static, KeyPair>,
    algorithm: &'static SignatureAlgorithm,
}

fn ca() -> Ca {
    ca_for(&PKCS_ECDSA_P256_SHA256)
}

fn ca_for(algorithm: &'static SignatureAlgorithm) -> Ca {
    let key = KeyPair::generate_for(algorithm).expect("key");
    let mut params = CertificateParams::new(Vec::new()).expect("params");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let pem = params.self_signed(&key).expect("ca").pem();
    Ca {
        pem,
        issuer: Issuer::new(params, key),
        algorithm,
    }
}

/// A TLS server that only speaks TLS 1.3 with the hybrid group.
async fn spawn_server(ca: &Ca) -> String {
    spawn_server_with(ca, vec![aws_lc_rs::kx_group::X25519MLKEM768]).await
}

/// What the test server does with the upgrade request once TLS is established.
#[derive(Clone, Copy)]
enum Upgrade {
    Accept,
    Refuse,
    Stall,
}

/// A TLS 1.3 server that offers exactly `kx_groups`; its leaf key uses the
/// algorithm of `ca`.
async fn spawn_server_with(ca: &Ca, kx_groups: Vec<&'static dyn SupportedKxGroup>) -> String {
    spawn_server_at(ca, kx_groups, Upgrade::Accept, Ipv4Addr::LOCALHOST.into()).await
}

/// Listens on `ip`; the URL and the certificate name it as `localhost` for
/// IPv4 and by the address itself for IPv6.
async fn spawn_server_at(
    ca: &Ca,
    kx_groups: Vec<&'static dyn SupportedKxGroup>,
    upgrade: Upgrade,
    ip: IpAddr,
) -> String {
    let (name, host) = match ip {
        IpAddr::V4(_) => ("localhost".to_owned(), "localhost".to_owned()),
        IpAddr::V6(v6) => (v6.to_string(), format!("[{v6}]")),
    };
    let key = KeyPair::generate_for(ca.algorithm).expect("key");
    let cert = CertificateParams::new(vec![name])
        .expect("params")
        .signed_by(&key, &ca.issuer)
        .expect("leaf");
    let provider = CryptoProvider {
        kx_groups,
        ..aws_lc_rs::default_provider()
    };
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
    let listener = TcpListener::bind((ip, 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else {
                    return;
                };
                if matches!(upgrade, Upgrade::Stall) {
                    // Holds the TLS stream open without ever answering.
                    let _tls = tls;
                    return std::future::pending().await;
                }
                #[expect(
                    clippy::result_large_err,
                    reason = "the signature is fixed by tungstenite's handshake callback"
                )]
                let select = |_: &Request, mut response: Response| {
                    if matches!(upgrade, Upgrade::Refuse) {
                        let mut refusal = ErrorResponse::new(None);
                        *refusal.status_mut() = StatusCode::UNAUTHORIZED;
                        return Err(refusal);
                    }
                    response
                        .headers_mut()
                        .insert(SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static("pjs.v1"));
                    Ok(response)
                };
                if let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(tls, select).await {
                    // `connect` returns when the connection ends, so end it cleanly.
                    let _ = socket.close(None).await;
                    while let Some(Ok(_)) = socket.next().await {}
                }
            });
        }
    });
    format!("wss://{host}:{port}/ws")
}

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogCapture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("log lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl LogCapture {
    fn contents(&self) -> String {
        String::from_utf8(self.0.lock().expect("log lock").clone()).expect("utf8 log")
    }

    fn install(&self) -> tracing::subscriber::DefaultGuard {
        let sink = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || sink.clone())
                .with_ansi(false)
                .finish(),
        )
    }
}

fn trusting(url: &str, ca: &Ca) -> PjsWebSocketClient {
    let roots = CustomRoots::from_pem(ca.pem.as_bytes()).expect("roots");
    PjsWebSocketClient::new(url)
        .expect("client")
        .with_trust_roots(TrustRoots::Custom(roots))
}

fn assert_handshake_failure(error: &pjson_rs::Error) {
    let cause = std::error::Error::source(error).and_then(|e| e.downcast_ref::<ConnectError>());
    let Some(ConnectError::TlsHandshake(source)) = cause else {
        panic!("expected a TLS handshake failure: {error:?}");
    };
    assert!(
        matches!(
            source.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::AlertReceived(
                AlertDescription::HandshakeFailure
            ))
        ),
        "{source:?}"
    );
}

#[tokio::test]
async fn test_wss_with_private_ca_connects_using_the_hybrid_group() {
    let log = LogCapture::default();
    let _guard = log.install();
    let ca = ca();
    let url = spawn_server(&ca).await;

    let client = trusting(&url, &ca);

    timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the server closes the connection")
        .expect("connects");
    assert!(!log.contents().contains("WARN"), "{}", log.contents());
}

#[tokio::test]
async fn test_ml_dsa_certificate_chains_connect_under_custom_roots() {
    for algorithm in [&PKCS_ML_DSA_44, &PKCS_ML_DSA_65, &PKCS_ML_DSA_87] {
        let ca = ca_for(algorithm);
        let url = spawn_server(&ca).await;

        let client = trusting(&url, &ca).with_key_exchange(KeyExchange::RequirePostQuantum);

        timeout(Duration::from_secs(5), client.connect())
            .await
            .expect("the server closes the connection")
            .expect("connects over an ML-DSA chain");
    }
}

#[tokio::test]
async fn test_prefer_mode_still_connects_to_a_classical_only_server() {
    let log = LogCapture::default();
    let _guard = log.install();
    let ca = ca();
    let url = spawn_server_with(&ca, vec![aws_lc_rs::kx_group::X25519]).await;

    let client = trusting(&url, &ca);

    timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the server closes the connection")
        .expect("connects with a classical group");
    let output = log.contents();
    assert!(
        output.contains("WARN") && output.contains("classical key exchange"),
        "{output}"
    );
}

/// Connects with a credential to a server that does not complete the upgrade
/// and returns the captured log.
async fn log_of_failed_upgrade(
    kx_groups: Vec<&'static dyn SupportedKxGroup>,
    upgrade: Upgrade,
) -> String {
    let log = LogCapture::default();
    let _guard = log.install();
    let ca = ca();
    let url = spawn_server_at(&ca, kx_groups, upgrade, Ipv4Addr::LOCALHOST.into()).await;
    let mut config = WebSocketClientConfig::default();
    // Windows takes about 2 s to get a refusal from `::1`, which `localhost` tries first.
    config.connect_timeout = ConnectTimeout::new(Duration::from_secs(5)).expect("non-zero");
    let token = SecretToken::new("s3cret-token".to_owned()).expect("token");
    let client = trusting(&format!("{url}?ticket=query-secret"), &ca)
        .with_config(config)
        .with_credential(UpgradeCredential::Bearer(token));

    timeout(Duration::from_secs(10), client.connect())
        .await
        .expect("the attempt ends")
        .expect_err("the upgrade does not complete");
    log.contents()
}

#[tokio::test]
async fn test_classical_fallback_is_logged_when_the_upgrade_fails() {
    for upgrade in [Upgrade::Refuse, Upgrade::Stall] {
        let output = log_of_failed_upgrade(vec![aws_lc_rs::kx_group::X25519], upgrade).await;

        let warnings: Vec<_> = output.lines().filter(|l| l.contains("WARN")).collect();
        assert_eq!(warnings.len(), 1, "{output}");
        assert!(warnings[0].ends_with("group=X25519"), "{output}");
        assert!(!warnings[0].contains("localhost"), "{output}");
        assert!(!output.contains("s3cret-token"), "{output}");
        assert!(!output.contains("query-secret"), "{output}");
    }
}

#[tokio::test]
async fn test_failed_upgrade_after_a_hybrid_handshake_logs_no_warning() {
    for upgrade in [Upgrade::Refuse, Upgrade::Stall] {
        let output =
            log_of_failed_upgrade(vec![aws_lc_rs::kx_group::X25519MLKEM768], upgrade).await;

        assert!(!output.contains("WARN"), "{output}");
    }
}

#[tokio::test]
async fn test_require_mode_refuses_a_classical_only_server() {
    let ca = ca();
    let url = spawn_server_with(&ca, vec![aws_lc_rs::kx_group::X25519]).await;

    let client = trusting(&url, &ca).with_key_exchange(KeyExchange::RequirePostQuantum);

    let error = timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the handshake ends")
        .expect_err("a classical key exchange is refused");
    assert_handshake_failure(&error);
}

#[tokio::test]
async fn test_switching_to_require_mode_after_a_connection_refreshes_the_tls_config() {
    let ca = ca();
    let url = spawn_server_with(&ca, vec![aws_lc_rs::kx_group::X25519]).await;
    let client = trusting(&url, &ca);
    timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the server closes the connection")
        .expect("prefer mode connects with a classical group");

    let client = client.with_key_exchange(KeyExchange::RequirePostQuantum);

    let error = timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the handshake ends")
        .expect_err("the cached prefer-mode config must not survive the switch");
    assert_handshake_failure(&error);
}

#[tokio::test]
async fn test_require_mode_connects_to_a_hybrid_server() {
    let ca = ca();
    let url = spawn_server(&ca).await;

    let client = trusting(&url, &ca).with_key_exchange(KeyExchange::RequirePostQuantum);

    timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the server closes the connection")
        .expect("connects with the hybrid group");
}

#[tokio::test]
async fn test_wss_by_ipv6_literal_verifies_the_address_in_the_certificate() {
    let ca = ca();
    let url = spawn_server_at(
        &ca,
        vec![aws_lc_rs::kx_group::X25519MLKEM768],
        Upgrade::Accept,
        Ipv6Addr::LOCALHOST.into(),
    )
    .await;

    let client = trusting(&url, &ca);

    timeout(Duration::from_secs(5), client.connect())
        .await
        .expect("the server closes the connection")
        .expect("connects by address");
}

#[tokio::test]
async fn test_wss_with_unknown_ca_or_wrong_name_fails() {
    let trusted = ca();
    let url = spawn_server(&trusted).await;

    let limit = Duration::from_secs(5);

    let unknown_ca = trusting(&url, &ca());
    let result = timeout(limit, unknown_ca.connect()).await;
    assert!(matches!(result, Ok(Err(_))));
    let by_address = url.replace("localhost", "127.0.0.1");
    let wrong_name = trusting(&by_address, &trusted);
    let result = timeout(limit, wrong_name.connect()).await;
    assert!(matches!(result, Ok(Err(_))));
}

#[test]
fn test_non_websocket_schemes_and_empty_roots_are_rejected() {
    assert!(PjsWebSocketClient::new("https://example.com/ws").is_err());
    assert!(CustomRoots::from_pem(b"").is_err());
}

#[tokio::test]
async fn test_stalled_handshake_fails_after_the_connect_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("addr"));
    let mut config = WebSocketClientConfig::default();
    config.connect_timeout = ConnectTimeout::new(Duration::from_millis(200)).expect("non-zero");
    let client = PjsWebSocketClient::new(&url)
        .expect("client")
        .with_config(config);

    let result = timeout(Duration::from_secs(5), client.connect()).await;

    assert!(matches!(result, Ok(Err(_))));
}
