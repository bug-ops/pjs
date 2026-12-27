//! #1014: a request refused for lack of capacity is logged.
//!
//! The throttle is process-wide, so this file holds a single test.

#![cfg(feature = "http-server")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::{http::StatusCode, response::IntoResponse};
use pjson_rs::application::ApplicationError;
use pjson_rs::domain::DomainError;
use pjson_rs::infrastructure::http::PjsError;

#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log lock").extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn refuse(reason: &str) -> StatusCode {
    PjsError::Application(ApplicationError::Domain(DomainError::ResourceExhausted(
        reason.to_owned(),
    )))
    .into_response()
    .status()
}

#[test]
fn a_capacity_refusal_is_warned_once_with_its_reason() {
    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        for _ in 0..2 {
            assert_eq!(
                refuse("Session limit of 1 reached"),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
    });

    let logs = String::from_utf8_lossy(&buffer.0.lock().expect("log lock")).into_owned();
    let warnings: Vec<_> = logs
        .lines()
        .filter(|line| line.contains(" WARN "))
        .collect();
    assert_eq!(warnings.len(), 1, "{logs}");
    assert!(warnings[0].contains("Session limit of 1 reached"), "{logs}");
}
