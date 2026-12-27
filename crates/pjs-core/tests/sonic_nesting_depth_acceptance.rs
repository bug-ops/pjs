//! The sonic-rs backend returns, without overflowing the stack, on deeply nested
//! input (#622).
//!
//! Runs on the default test-thread stack: the workspace `profile.dev.package.sonic-rs`
//! override keeps sonic-rs frames small enough for depths up to its own limit.

#![cfg(feature = "http-server")]

use pjson_rs::config::security::MAX_SAFE_JSON_DEPTH;

fn parses_nested_arrays(depth: usize) -> bool {
    let json = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    sonic_rs::from_str::<sonic_rs::Value>(&json).is_ok()
}

#[test]
fn test_sonic_accepts_nesting_beyond_debug_stack_threshold() {
    assert!(parses_nested_arrays(200));
}

#[test]
fn test_sonic_accepts_shallow_nesting() {
    assert!(parses_nested_arrays(32));
}

#[test]
fn test_sonic_handles_max_safe_depth_without_panic_or_overflow() {
    // Ok or Err are both acceptable: the guarantee is that the parser returns.
    let _ = parses_nested_arrays(MAX_SAFE_JSON_DEPTH);
}

#[test]
fn test_sonic_handles_pathological_nesting_without_panic_or_overflow() {
    let _ = parses_nested_arrays(1_000_000);
}
