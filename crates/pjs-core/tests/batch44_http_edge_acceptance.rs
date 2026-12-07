//! Acceptance tests for #867, #868, #869 and #849 (plan contract 6).

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod common;

use std::{convert::Infallible, net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::ConnectInfo,
    http::{Request, Response, StatusCode, header},
};
use pjson_rs::domain::principal::{PrincipalName, TokenSubject};
use pjson_rs::infrastructure::http::{
    auth::{ApiKeyAuthLayer, ApiKeyConfig, JwtAuthLayer, TokenRejected, TokenVerifier},
    axum_adapter::{
        HttpServerConfig, create_pjs_router_with_auth, create_pjs_router_with_rate_limit_and_config,
    },
    middleware::RateLimitMiddleware,
};
use pjson_rs::security::rate_limit::RateLimitConfig;
use tower::{Layer, Service, ServiceExt};

const ORIGIN: &str = "http://app.example";

fn config() -> HttpServerConfig {
    HttpServerConfig::new(vec![ORIGIN.to_owned()])
}

fn api_key_layer() -> ApiKeyAuthLayer {
    ApiKeyAuthLayer::new(
        ApiKeyConfig::new([(PrincipalName::new("t").expect("name"), "t")]).expect("key config"),
    )
}

fn api_key_router() -> Router {
    create_pjs_router_with_auth(&config(), api_key_layer())
        .expect("router")
        .with_state(common::create_test_app_state())
}

fn header_list(response: &Response<Body>, name: header::HeaderName) -> Vec<String> {
    response
        .headers()
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|item| item.trim().to_ascii_lowercase())
        .collect()
}

// #867
#[tokio::test]
async fn test_cors_preflight_allows_the_api_key_header() {
    let request = Request::builder()
        .method("OPTIONS")
        .uri("/pjs/sessions")
        .header(header::ORIGIN, ORIGIN)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            "content-type,x-pjs-api-key",
        )
        .body(Body::empty())
        .expect("request");

    let response = api_key_router().oneshot(request).await.expect("responds");

    let allowed = header_list(&response, header::ACCESS_CONTROL_ALLOW_HEADERS);
    for name in ["content-type", "authorization", "x-pjs-api-key"] {
        assert!(
            allowed.iter().any(|item| item == name),
            "{name}: {allowed:?}"
        );
    }
}

// #868
#[tokio::test]
async fn test_cors_exposes_rate_limit_and_total_count_headers_on_429() {
    let limiter = RateLimitMiddleware::new(RateLimitConfig {
        max_requests_per_window: 1,
        window_duration: Duration::from_secs(60),
        ..RateLimitConfig::default()
    });
    let router: Router = create_pjs_router_with_rate_limit_and_config(&config(), limiter)
        .expect("router")
        .with_state(common::create_test_app_state());
    let request = || {
        let mut request = Request::builder()
            .uri("/pjs/health")
            .header(header::ORIGIN, ORIGIN)
            .body(Body::empty())
            .expect("request");
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
        request
    };
    router.clone().oneshot(request()).await.expect("responds");

    let response = router.oneshot(request()).await.expect("responds");

    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let exposed = header_list(&response, header::ACCESS_CONTROL_EXPOSE_HEADERS);
    for name in [
        "retry-after",
        "x-ratelimit-limit",
        "x-ratelimit-remaining",
        "x-ratelimit-reset",
        "x-total-count",
    ] {
        assert!(
            exposed.iter().any(|item| item == name),
            "{name}: {exposed:?}"
        );
    }
}

#[derive(Clone)]
struct ExactToken;

impl TokenVerifier for ExactToken {
    fn verify(&self, token: &str) -> Result<TokenSubject, TokenRejected> {
        if token == "t" {
            Ok(PrincipalName::new("t").expect("name").into())
        } else {
            Err(TokenRejected)
        }
    }
}

async fn call_layer<L, S>(layer: L, authorization: Option<&str>) -> Response<Body>
where
    L: Layer<tower::util::BoxCloneService<Request<Body>, Response<Body>, Infallible>, Service = S>,
    S: Service<Request<Body>, Response = Response<Body>, Error = Infallible>,
{
    let inner = tower::util::BoxCloneService::new(tower::service_fn(|_: Request<Body>| async {
        Ok::<_, Infallible>(Response::new(Body::empty()))
    }));
    let mut request = Request::builder().uri("/pjs/sessions");
    if let Some(value) = authorization {
        request = request.header(header::AUTHORIZATION, value);
    }
    layer
        .layer(inner)
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("infallible")
}

// #869
#[tokio::test]
async fn test_unauthorized_responses_carry_a_bearer_challenge() {
    let api_key = call_layer(api_key_layer(), None).await;
    let jwt = call_layer(JwtAuthLayer::new(ExactToken), Some("Bearer wrong")).await;

    for response in [api_key, jwt] {
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(header::WWW_AUTHENTICATE),
            Some(&header::HeaderValue::from_static("Bearer"))
        );
    }
}

// #849
async fn assert_both_layers_accept(authorization: &str) {
    let api_key = call_layer(api_key_layer(), Some(authorization)).await;
    let jwt = call_layer(JwtAuthLayer::new(ExactToken), Some(authorization)).await;

    assert_eq!(api_key.status(), StatusCode::OK, "api key layer");
    assert_eq!(jwt.status(), StatusCode::OK, "jwt layer");
}

#[tokio::test]
async fn test_both_auth_layers_accept_two_spaces_after_the_scheme() {
    assert_both_layers_accept("Bearer  t").await;
}

#[tokio::test]
async fn test_both_auth_layers_accept_a_lowercase_scheme() {
    assert_both_layers_accept("bearer t").await;
}
