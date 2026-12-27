//! Acceptance tests for #778 and #1026: session and WebSocket frame limits of
//! `SecurityConfig` that nothing enforced are gone. A configuration that still
//! carries their keys must keep loading (the serde structs do not deny unknown
//! fields). The enforced bounds are `MaxConcurrentStreams` (covered by
//! `http_create_session_stream_limit_acceptance`) and
//! `RateLimitConfig::max_frame_size`.

use pjson_rs::{SecurityConfig, Validate};
use serde_json::{Value, json};

#[test]
fn test_security_config_serializes_without_unenforced_limits() {
    let config = serde_json::to_value(SecurityConfig::default()).expect("config serializes");

    assert!(config.get("sessions").is_none(), "{config}");
    assert!(
        config["network"].get("max_websocket_frame_size").is_none(),
        "{config}"
    );
}

#[test]
fn test_config_with_the_removed_keys_still_deserializes() {
    let mut json = serde_json::to_value(SecurityConfig::default()).expect("config serializes");
    json["sessions"] = json!({
        "max_session_id_length": 128,
        "min_session_id_length": 8,
        "max_streams_per_session": 100,
    });
    json["network"]["max_websocket_frame_size"] = Value::from(16 * 1024 * 1024);

    let config: SecurityConfig = serde_json::from_value(json).expect("legacy keys are ignored");

    assert!(config.validated().is_ok());
}
