//! Gap test for #824/#892: `/metrics` gauges count the sessions of every owner
//! while `/pjs/stats` counts only the caller's. Its own binary, because the
//! Prometheus recorder is process-global.

#![cfg(all(feature = "http-server", feature = "metrics"))]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

mod batch25_support;
mod http_metrics_support;

use std::sync::Arc;

use axum::Router;
use batch25_support::{call, started_stream};
use http_metrics_support::{scrape, value_of};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{
        auth::{ApiKeyAuthLayer, ApiKeyConfig},
        axum_adapter::{HttpServerConfig, PjsAppState, create_pjs_router_with_auth},
    },
};

type State = PjsAppState<GatInMemoryStreamRepository, InMemoryEventPublisher>;

#[tokio::test]
async fn test_metrics_gauges_are_global_while_stats_are_per_owner() {
    let name = |text: &str| PrincipalName::new(text).expect("name");
    let keys = ApiKeyConfig::new([(name("alice"), "key-a"), (name("bob"), "key-b")]).expect("keys");
    let router: Router<State> =
        create_pjs_router_with_auth(&HttpServerConfig::default(), ApiKeyAuthLayer::new(keys))
            .expect("router");
    let api = router.with_state(PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    ));
    let alice = Some(("X-PJS-API-Key", "key-a"));
    started_stream(&api, alice).await;
    started_stream(&api, Some(("X-PJS-API-Key", "key-b"))).await;

    let (_, own) = call(&api, alice, "GET", "/pjs/stats", None).await;
    let scraped = scrape(&api).await;

    assert_eq!(own["active_sessions"], 1, "{own}");
    assert_eq!(
        value_of(&scraped, "pjs_active_sessions", &[]),
        Some(2.0),
        "{scraped}"
    );
}
