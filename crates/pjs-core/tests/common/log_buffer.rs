//! In-memory capture of `tracing` output, so a test can assert on log lines.
//!
//! Included on its own with `#[path]`, so that a log test does not also build
//! the mocks and run the self-tests of `common`.

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::io::Write;
use std::sync::{Arc, Mutex};

use tracing::{Level, subscriber::DefaultGuard};

/// The formatted log output captured so far; clones share it.
#[derive(Clone, Default)]
pub struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
    /// The captured output as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("log lock")).into_owned()
    }
}

impl Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Captures events up to `max_level` on the current thread until the guard is
/// dropped; `#[tokio::test]` runs spawned tasks on that same thread.
pub fn capture_logs(max_level: Level) -> (LogBuffer, DefaultGuard) {
    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(max_level)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    (buffer, tracing::subscriber::set_default(subscriber))
}
