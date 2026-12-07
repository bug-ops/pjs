//! Gap tests for #824 (every session route is owner-gated, the owner is never
//! serialized) and #827 (a tickets-only upgrade needs a valid ticket).

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::sync::Arc;

use axum::{Router, http::StatusCode};
use batch25_support::{call, started_stream};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{
        auth::{ApiKeyAuthLayer, ApiKeyConfig},
        axum_adapter::{HttpServerConfig, PjsAppState, create_pjs_router_with_auth},
    },
};

const A: Option<(&str, &str)> = Some(("X-PJS-API-Key", "key-tenant-a"));
const B: Option<(&str, &str)> = Some(("X-PJS-API-Key", "key-tenant-b"));

type State = PjsAppState<GatInMemoryStreamRepository, InMemoryEventPublisher>;

fn api() -> Router {
    let name = |text: &str| PrincipalName::new(text).expect("valid name");
    let keys = ApiKeyConfig::new([
        (name("tenant-alice"), "key-tenant-a"),
        (name("tenant-bob"), "key-tenant-b"),
    ])
    .expect("keys");
    let router: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), ApiKeyAuthLayer::new(keys))
            .expect("router");
    router.with_state(PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    ))
}

#[tokio::test]
async fn test_health_and_stats_are_owner_gated_and_no_response_names_the_owner() {
    let api = api();
    let (session, _) = started_stream(&api, A).await;
    let base = format!("/pjs/sessions/{session}");

    for uri in [format!("{base}/health"), format!("{base}/stats")] {
        let (status, body) = call(&api, B, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        let (status, body) = call(&api, A, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    }
    for uri in [base.as_str(), "/pjs/sessions", "/pjs/sessions/search"] {
        let (status, body) = call(&api, A, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let text = body.to_string();
        assert!(text.contains(&session), "{uri}: {text}");
        assert!(!text.contains("tenant-alice"), "{uri}: {text}");
        assert!(!text.contains("\"owner\""), "{uri}: {text}");
    }
}

#[cfg(feature = "http-auth-jwt")]
#[tokio::test]
async fn test_equal_subject_from_another_issuer_is_another_owner() {
    use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, encode};
    use pjson_rs::infrastructure::http::auth::{JsonWebTokenVerifier, JwtAuthLayer};
    use serde_json::{Value, json};

    let secret = [b'k'; 32];
    let verifier = JsonWebTokenVerifier::<Value>::new(
        DecodingKey::from_secret(&secret).expect("secret"),
        Validation::new(Algorithm::HS256),
    )
    .expect("verifier");
    let router: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), JwtAuthLayer::new(verifier))
            .expect("router");
    let api = router.with_state(PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    ));
    let bearer = |issuer: Option<&str>| {
        let mut claims = json!({"sub": "alice", "exp": 4_000_000_000_u64});
        if let Some(issuer) = issuer {
            claims["iss"] = json!(issuer);
        }
        let key = EncodingKey::from_secret(&secret).expect("secret");
        let token = encode(&Header::new(Algorithm::HS256), &claims, &key).expect("token");
        format!("Bearer {token}")
    };
    let owner = bearer(Some("idp-a"));
    let (session, _) = started_stream(&api, Some(("authorization", &owner))).await;
    let uri = format!("/pjs/sessions/{session}");

    for (token, expected) in [
        (owner, StatusCode::OK),
        (bearer(Some("idp-b")), StatusCode::NOT_FOUND),
        (bearer(None), StatusCode::NOT_FOUND),
    ] {
        let credential = Some(("authorization", token.as_str()));
        let (status, body) = call(&api, credential, "GET", &uri, None).await;
        assert_eq!(status, expected, "{body}");
    }
}

#[cfg(feature = "websocket-server")]
#[tokio::test]
async fn test_tickets_only_upgrade_without_a_valid_ticket_is_401() {
    use pjson_rs::infrastructure::{WsTicketLayer, WsTicketStore};

    let layer = WsTicketLayer::tickets_only(Arc::new(WsTicketStore::default()));
    let router = Router::new()
        .route("/ws", axum::routing::get(|| async { "reached" }))
        .layer(layer);
    let forged = ("sec-websocket-protocol", "pjs.v1, pjs.ticket.forged");

    for offer in [None, Some(forged)] {
        let (status, _) = call(&router, offer, "GET", "/ws", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{offer:?}");
    }
}
