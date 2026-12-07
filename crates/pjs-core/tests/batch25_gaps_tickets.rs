//! Gap test for #827: the ticket route answers an exhausted quota with 429 and a
//! full store with 503, both with `Retry-After`.

#![cfg(feature = "websocket-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::num::{NonZeroU16, NonZeroUsize};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::{
    TicketQuota, TicketTtl, WsTicketStore, create_ws_ticket_router,
    http::auth::{ApiKeyAuthLayer, ApiKeyConfig},
};
use tower::ServiceExt;

/// Issues a ticket; returns the status and the `Retry-After` seconds.
async fn issue(router: &Router, key: Option<&str>) -> (StatusCode, Option<u64>) {
    let mut request = Request::post("/pjs/ws/tickets");
    if let Some(key) = key {
        request = request.header("X-PJS-API-Key", key);
    }
    let request = request.body(Body::empty()).expect("request");
    let response = router.clone().oneshot(request).await.expect("responds");
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .map(|value| value.to_str().expect("ascii").parse().expect("seconds"));
    (response.status(), retry_after)
}

#[tokio::test]
async fn test_ticket_route_quota_is_429_and_full_store_is_503_with_retry_after() {
    let store = WsTicketStore::new(
        NonZeroUsize::new(2).expect("non-zero"),
        TicketTtl::new(Duration::from_secs(30)).expect("ttl"),
        TicketQuota::new(NonZeroU16::MIN),
    )
    .expect("quota fits");
    let store = Arc::new(store);
    let name = |text: &str| PrincipalName::new(text).expect("name");
    let keys = ApiKeyConfig::new([(name("alice"), "key-a"), (name("bob"), "key-b")]).expect("keys");
    let authenticated =
        create_ws_ticket_router(Arc::clone(&store)).layer(ApiKeyAuthLayer::new(keys));
    let open = create_ws_ticket_router(store);

    assert_eq!(issue(&authenticated, Some("key-a")).await.0, StatusCode::OK);
    let over_quota = issue(&authenticated, Some("key-a")).await;
    assert_eq!(issue(&authenticated, Some("key-b")).await.0, StatusCode::OK);
    let full = issue(&open, None).await;

    for ((status, retry_after), expected) in [
        (over_quota, StatusCode::TOO_MANY_REQUESTS),
        (full, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        assert_eq!(status, expected);
        assert!(
            retry_after.is_some_and(|seconds| (1..=30).contains(&seconds)),
            "{status}: {retry_after:?}"
        );
    }
}
