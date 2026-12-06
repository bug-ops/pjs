//! Acceptance tests for #778: `SessionLimits::max_streams_per_session` was
//! enforced nowhere and contradicted the type-level 1000-stream bound, so the
//! field is gone. A configuration that still carries the key must keep
//! loading (the serde structs do not deny unknown fields). The effective
//! per-session bound is `MaxConcurrentStreams`, covered by
//! `http_create_session_stream_limit_acceptance`.

use pjson_rs::{SecurityConfig, Validate};
use serde_json::Value;

#[test]
fn test_session_limits_serialize_without_max_streams_per_session() {
    let sessions =
        serde_json::to_value(SecurityConfig::default()).expect("config serializes")["sessions"]
            .clone();

    let keys: Vec<&String> = sessions
        .as_object()
        .expect("sessions is an object")
        .keys()
        .collect();

    assert!(
        !keys.iter().any(|key| *key == "max_streams_per_session"),
        "{keys:?}"
    );
    assert!(
        keys.iter().any(|key| *key == "max_session_id_length"),
        "{keys:?}"
    );
}

#[test]
fn test_config_with_the_removed_key_still_deserializes() {
    let mut json = serde_json::to_value(SecurityConfig::default()).expect("config serializes");
    json["sessions"]["max_streams_per_session"] = Value::from(100);

    let config: SecurityConfig = serde_json::from_value(json).expect("legacy key is ignored");

    assert!(config.validated().is_ok());
}
