//! A session belongs to an (issuer, subject) pair: equal subjects of different
//! issuers are different principals.

#![cfg(all(feature = "http-auth-jwt", feature = "http-auth-ml-dsa"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{
        auth::{
            AlgorithmPolicy, JsonWebTokenVerifier, JwtAuthLayer, MlDsaAlgorithm, MlDsaSigningKey,
            MlDsaVerifier,
        },
        axum_adapter::{HttpServerConfig, PjsAppState, create_pjs_router_with_auth},
    },
};
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
const EXP: u64 = 4_000_000_000;

fn app<V: pjson_rs::infrastructure::http::auth::TokenVerifier>(verifier: V) -> Router {
    create_pjs_router_with_auth(&HttpServerConfig::default(), JwtAuthLayer::new(verifier))
        .expect("router")
        .with_state(PjsAppState::new(
            Arc::new(GatInMemoryStreamRepository::new()),
            Arc::new(InMemoryEventPublisher::new()),
        ))
}

async fn send(app: &Router, token: &str, method: &str, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{}"))
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

async fn assert_isolated(app: Router, sign: impl Fn(Value) -> String) {
    let first = sign(json!({"sub": "alice", "iss": "one", "exp": EXP}));
    let (status, created) = send(&app, &first, "POST", "/pjs/sessions").await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let uri = format!(
        "/pjs/sessions/{}",
        created["session_id"].as_str().expect("id")
    );

    assert_eq!(send(&app, &first, "GET", &uri).await.0, StatusCode::OK);
    for other in [
        json!({"sub": "alice", "iss": "two", "exp": EXP}),
        json!({"sub": "alice", "exp": EXP}),
    ] {
        let status = send(&app, &sign(other.clone()), "GET", &uri).await.0;
        assert_eq!(status, StatusCode::NOT_FOUND, "{other}");
    }
    for invalid in [json!(7), json!(null), json!(["one"]), json!("")] {
        let token = sign(json!({"sub": "alice", "iss": invalid, "exp": EXP}));
        let status = send(&app, &token, "GET", &uri).await.0;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{invalid}");
    }
}

#[tokio::test]
async fn test_jwt_sessions_are_isolated_per_issuer() {
    let verifier = JsonWebTokenVerifier::<Value>::new_with_policy(
        DecodingKey::from_secret(SECRET).expect("secret"),
        Validation::new(Algorithm::HS256),
        AlgorithmPolicy::AllowClassical,
    )
    .expect("verifier");

    assert_isolated(app(verifier), |claims| {
        let key = EncodingKey::from_secret(SECRET).expect("secret");
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &key).expect("token")
    })
    .await;
}

#[tokio::test]
async fn test_ml_dsa_sessions_are_isolated_per_issuer() {
    let signer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("key");
    let verifier = MlDsaVerifier::new(signer.public_key());

    assert_isolated(app(verifier), |claims| signer.sign(&claims).expect("token")).await;
}
