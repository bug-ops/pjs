//! Acceptance tests for #824 (session ownership), #892 (stats over retained
//! sessions) and #894 (unknown stream fields rejected). Also pins #842: the
//! application state has no stream store.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;

use std::sync::Arc;

use axum::{Router, http::StatusCode};
use batch25_support::{call, started_stream};
use pjson_rs::domain::{principal::PrincipalName, value_objects::SessionId};
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{
        auth::{ApiKeyAuthLayer, ApiKeyConfig},
        axum_adapter::{HttpServerConfig, PjsAppState, create_pjs_router_with_auth},
    },
};
use serde_json::json;

const A: Option<(&str, &str)> = Some(("X-PJS-API-Key", "key-tenant-a"));
const B: Option<(&str, &str)> = Some(("X-PJS-API-Key", "key-tenant-b"));

type State = PjsAppState<GatInMemoryStreamRepository, InMemoryEventPublisher>;

fn state(repository: Arc<GatInMemoryStreamRepository>) -> State {
    PjsAppState::new(repository, Arc::new(InMemoryEventPublisher::new()))
}

fn api() -> Router {
    let name = |text: &str| PrincipalName::new(text).expect("valid name");
    let keys = ApiKeyConfig::new([
        (name("alice"), "key-tenant-a"),
        (name("bob"), "key-tenant-b"),
    ])
    .expect("keys");
    let router: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), ApiKeyAuthLayer::new(keys))
            .expect("router");
    router.with_state(state(Arc::new(GatInMemoryStreamRepository::new())))
}

#[tokio::test]
async fn test_session_routes_foreign_principal_gets_unknown_session_404_without_effect() {
    let api = api();
    let (session, stream) = started_stream(&api, A).await;
    let base = format!("/pjs/sessions/{session}");
    let unknown_id = SessionId::new().to_string();
    let (_, unknown) = call(&api, B, "GET", &format!("/pjs/sessions/{unknown_id}"), None).await;

    for (method, uri, body) in [
        ("GET", base.clone(), None),
        ("GET", stream.clone(), None),
        ("GET", format!("{stream}/frames"), None),
        ("GET", format!("{stream}/frames/stream"), None),
        ("GET", format!("{base}/dictionary"), None),
        ("POST", format!("{base}/streams"), Some(json!({"data": {}}))),
        ("POST", format!("{stream}/start"), None),
        ("POST", format!("{stream}/generate-frames"), Some(json!({}))),
        ("POST", format!("{stream}/cancel"), None),
        ("POST", format!("{base}/close"), None),
    ] {
        let (status, response) = call(&api, B, method, &uri, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {response}");
        // The same body as for an id that does not exist.
        assert_eq!(
            response.to_string().replace(&session, "ID"),
            unknown.to_string().replace(&unknown_id, "ID"),
            "{method} {uri}"
        );
    }

    let generate = format!("{stream}/generate-frames");
    let (status, body) = call(&api, A, "POST", &generate, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "owner is unaffected: {body}");
}

#[tokio::test]
async fn test_list_search_and_stats_are_scoped_to_the_owner_and_survive_close() {
    let api = api();
    let (session, _) = started_stream(&api, A).await;

    for uri in ["/pjs/sessions", "/pjs/sessions/search"] {
        let (status, own) = call(&api, A, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "{own}");
        assert!(own.to_string().contains(&session), "{uri}: {own}");
        let (_, other) = call(&api, B, "GET", uri, None).await;
        assert!(!other.to_string().contains(&session), "{uri}: {other}");
    }

    let close = format!("/pjs/sessions/{session}/close");
    let (status, body) = call(&api, A, "POST", &close, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (_, own) = call(&api, A, "GET", "/pjs/stats", None).await;
    assert_eq!(own["total_sessions"], 1, "{own}");
    assert_eq!(own["total_streams"], 1, "{own}");
    assert_eq!(own["active_sessions"], 0, "{own}");
    let (_, other) = call(&api, B, "GET", "/pjs/stats", None).await;
    assert_eq!(other["total_sessions"], 0, "{other}");
}

#[tokio::test]
async fn test_create_stream_removed_fields_are_rejected_with_400() {
    let api = api();
    let (session, _) = started_stream(&api, A).await;
    let uri = format!("/pjs/sessions/{session}/streams");

    for body in [
        json!({"data": {}, "priority_threshold": 100}),
        json!({"data": {}, "max_frames": 1}),
    ] {
        let (status, response) = call(&api, A, "POST", &uri, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    }
}

// Same name text under another auth scheme is another owner (plan Q3).
#[cfg(feature = "http-auth-jwt")]
#[tokio::test]
async fn test_api_key_name_and_equal_jwt_subject_are_different_owners() {
    use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, encode};
    use pjson_rs::infrastructure::http::auth::{JsonWebTokenVerifier, JwtAuthLayer};

    let secret = [b'k'; 32];
    let repository = Arc::new(GatInMemoryStreamRepository::new());
    let name = PrincipalName::new("alice").expect("valid name");
    let keys = ApiKeyConfig::new([(name, "key-tenant-a")]).expect("keys");
    let by_key: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), ApiKeyAuthLayer::new(keys))
            .expect("router");
    let verifier = JsonWebTokenVerifier::<serde_json::Value>::new(
        DecodingKey::from_secret(&secret).expect("secret"),
        Validation::new(Algorithm::HS256),
    )
    .expect("verifier");
    let by_token: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), JwtAuthLayer::new(verifier))
            .expect("router");
    let by_key = by_key.with_state(state(Arc::clone(&repository)));
    let by_token = by_token.with_state(state(repository));
    let (session, _) = started_stream(&by_key, A).await;
    let token = encode(
        &Header::new(Algorithm::HS256),
        &json!({"sub": "alice", "exp": 4_000_000_000_u64}),
        &EncodingKey::from_secret(&secret).expect("secret"),
    )
    .expect("token");
    let bearer = format!("Bearer {token}");
    let credential = Some(("authorization", bearer.as_str()));

    let uri = format!("/pjs/sessions/{session}");
    let (status, body) = call(&by_token, credential, "GET", &uri, None).await;

    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}
