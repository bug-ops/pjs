//! Acceptance tests for #753: the `Stream` lifecycle owns `completed_at`, so
//! it exists exactly when the state says so, and decoding validates.

#![expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use pjson_rs_domain::Stream;
use pjson_rs_domain::entities::stream::StreamConfig;
use pjson_rs_domain::value_objects::{JsonData, SessionId};
use serde_json::{Value, json};

const TS: &str = "2024-01-02T03:04:05Z";

fn new_stream() -> Stream {
    Stream::new(
        SessionId::new(),
        JsonData::from(json!({"a": 1})),
        StreamConfig::default(),
    )
}

fn streaming() -> Stream {
    let mut stream = new_stream();
    stream.start_streaming().unwrap();
    stream
}

fn completed() -> Stream {
    let mut stream = streaming();
    stream.complete().unwrap();
    stream
}

fn cancelled() -> Stream {
    let mut stream = streaming();
    stream.cancel().unwrap();
    stream
}

/// Every state the transitions can reach, including cancelling before streaming started.
fn reachable() -> Vec<(&'static str, Stream)> {
    let mut cancelled_early = new_stream();
    cancelled_early.cancel().unwrap();
    vec![
        ("preparing", new_stream()),
        ("streaming", streaming()),
        ("completed", completed()),
        ("cancelled", cancelled()),
        ("cancelled before streaming", cancelled_early),
    ]
}

#[test]
fn stream_completed_at_follows_the_state() {
    for (label, stream) in reachable() {
        let terminal = stream.is_finished();
        assert_eq!(stream.completed_at().is_some(), terminal, "{label}");
        assert_eq!(stream.duration().is_some(), terminal, "{label}");
    }
}

#[test]
fn stream_deserialize_rejects_the_removed_failed_state() {
    let value = mutated(&cancelled(), set("state", json!("Failed")));
    assert!(serde_json::from_value::<Stream>(value).is_err());
}

#[test]
fn stream_round_trips_through_json_for_every_reachable_state() {
    for (label, stream) in reachable() {
        let encoded = serde_json::to_string(&stream).unwrap();
        let decoded: Stream = serde_json::from_str(&encoded).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), encoded, "{label}");
        assert_eq!(decoded.state(), stream.state(), "{label}");
        assert_eq!(decoded.completed_at(), stream.completed_at(), "{label}");
        assert_eq!(decoded.metadata(), stream.metadata(), "{label}");
    }
}

fn mutated(base: &Stream, edit: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
    let mut value = serde_json::to_value(base).unwrap();
    edit(value.as_object_mut().unwrap());
    value
}

fn set(key: &'static str, value: Value) -> impl FnOnce(&mut serde_json::Map<String, Value>) {
    move |map| {
        map.insert(key.to_owned(), value);
    }
}

#[test]
fn stream_deserialize_rejects_state_and_terminal_data_that_disagree() {
    let stamp = json!(TS);
    let rows: Vec<(&str, Value)> = vec![
        (
            "preparing with completed_at",
            mutated(&new_stream(), set("completed_at", stamp.clone())),
        ),
        (
            "streaming with completed_at",
            mutated(&streaming(), set("completed_at", stamp.clone())),
        ),
        (
            "completed without completed_at",
            mutated(&completed(), set("completed_at", Value::Null)),
        ),
        (
            "cancelled without completed_at",
            mutated(&cancelled(), set("completed_at", Value::Null)),
        ),
    ];
    for (label, value) in rows {
        assert!(
            serde_json::from_value::<Stream>(value).is_err(),
            "must be rejected: {label}"
        );
    }
}

#[test]
fn stream_deserialize_rejects_a_zero_next_sequence() {
    let value = mutated(&new_stream(), set("next_sequence", json!(0)));
    assert!(serde_json::from_value::<Stream>(value).is_err());
}
