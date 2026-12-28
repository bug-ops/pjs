//! #1014: a request refused for lack of capacity is logged.
//!
//! The throttle is process-wide, so this file holds a single test.

#![cfg(feature = "http-server")]

#[path = "common/log_buffer.rs"]
mod log_buffer;

use axum::{http::StatusCode, response::IntoResponse};
use log_buffer::capture_logs;
use pjson_rs::application::ApplicationError;
use pjson_rs::domain::DomainError;
use pjson_rs::infrastructure::http::PjsError;

fn refuse(reason: &str) -> StatusCode {
    PjsError::Application(ApplicationError::Domain(DomainError::ResourceExhausted(
        reason.to_owned(),
    )))
    .into_response()
    .status()
}

#[test]
fn a_capacity_refusal_is_warned_once_with_its_reason() {
    let (buffer, _guard) = capture_logs(tracing::Level::INFO);

    for _ in 0..2 {
        assert_eq!(
            refuse("Session limit of 1 reached"),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    let logs = buffer.text();
    let warnings: Vec<_> = logs
        .lines()
        .filter(|line| line.contains(" WARN "))
        .collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(warnings[0].contains("Session limit of 1 reached"), "{logs}");
}
