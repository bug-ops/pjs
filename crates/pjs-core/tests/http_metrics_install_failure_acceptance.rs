//! Acceptance test for #786(4) and #818(1): when another library already owns
//! the process-global recorder, `/metrics` answers 500 with a generic body and
//! `install_global_recorder` reports the failure instead of caching it. Own
//! binary: the recorder is process-global.

#![cfg(all(feature = "http-server", feature = "metrics"))]

mod common;
mod http_metrics_support;

use axum::http::StatusCode;
use http_metrics_support::{send, send_with_body};
use pjson_rs::infrastructure::http::{
    axum_adapter::create_pjs_router, metrics::install_global_recorder,
};

#[tokio::test]
async fn competing_recorder_makes_metrics_unavailable_without_leaking_details() {
    metrics::set_global_recorder(metrics::NoopRecorder).expect("no recorder installed yet");
    let app = create_pjs_router().with_state(common::create_test_app_state());

    assert_eq!(send(&app, "GET", "/pjs/health").await, StatusCode::OK);
    for _ in 0..2 {
        let (status, body) = send_with_body(&app, "GET", "/metrics", "").await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body, "metrics recorder unavailable");
    }
    assert!(install_global_recorder().is_err());
}
