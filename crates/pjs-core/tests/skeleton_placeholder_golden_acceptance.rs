//! Golden test for #758 (track A): the skeleton entry points reachable from
//! `pjson-rs` — the domain `Stream` skeleton frame and `PriorityStreamer` —
//! produce identical placeholders, including `0.0` for floats. It uses only
//! items that exist today, so it compiles before track C's #758 step; the
//! shared `services::skeleton` function is pinned in
//! `pjs-domain/tests/skeleton_service_acceptance.rs`.

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use pjson_rs::stream::priority::{PriorityStreamFrame, PriorityStreamer};
use pjson_rs_domain::Stream;
use pjson_rs_domain::entities::frame::FrameBody;
use pjson_rs_domain::entities::stream::StreamConfig;
use pjson_rs_domain::services::skeleton;
use pjson_rs_domain::value_objects::{JsonData, MAX_DESERIALIZE_DEPTH, SessionId};
use proptest::prelude::*;
use serde_json::{Value, json};

fn golden_cases() -> Vec<(&'static str, Value, Value)> {
    vec![
        (
            "object members",
            json!({"s": "text", "i": 7, "f": 1.5, "b": true, "n": null, "a": [1, 2],
                   "o": {"s": "x", "f": 2.5, "a": [3]}}),
            json!({"s": null, "i": 0, "f": 0.0, "b": false, "n": null, "a": [],
                   "o": {"s": null, "f": 0.0, "a": []}}),
        ),
        ("root array", json!([1, {"a": 2}]), json!([])),
        ("root string", json!("text"), json!(null)),
        ("root integer", json!(7), json!(null)),
        ("root float", json!(1.5), json!(null)),
        ("root bool", json!(true), json!(null)),
        ("root null", json!(null), json!(null)),
    ]
}

fn stream_skeleton(document: &Value) -> Value {
    let mut stream = Stream::new(
        SessionId::new(),
        JsonData::from(document.clone()),
        StreamConfig::default(),
    );
    stream.start_streaming().expect("starts");
    let frame = stream.create_skeleton_frame().expect("skeleton frame");
    match frame.body() {
        FrameBody::Skeleton(data) => serde_json::to_value(data).expect("serializes"),
        other => panic!("expected a skeleton body, got {other:?}"),
    }
}

fn streamer_skeleton(document: &Value) -> Value {
    let plan = PriorityStreamer::new().analyze(document).expect("plan");
    plan.frames()
        .find_map(|frame| match frame {
            PriorityStreamFrame::Skeleton { data, .. } => Some(data.clone()),
            _ => None,
        })
        .expect("a skeleton frame")
}

#[test]
fn stream_skeleton_frame_matches_the_golden_placeholders() {
    for (name, document, expected) in golden_cases() {
        assert_eq!(stream_skeleton(&document), expected, "{name}");
    }
}

#[test]
fn priority_streamer_skeleton_matches_the_golden_placeholders() {
    for (name, document, expected) in golden_cases() {
        assert_eq!(streamer_skeleton(&document), expected, "{name}");
    }
}

#[test]
fn priority_streamer_float_placeholder_is_a_float() {
    let skeleton = streamer_skeleton(&json!({"x": 1.5, "n": 3}));

    assert!(skeleton["x"].is_f64(), "{skeleton}");
    assert!(!skeleton["n"].is_f64(), "{skeleton}");
}

/// `PriorityStreamer` builds objects of more than 11 members another way.
#[test]
fn priority_streamer_skeleton_matches_on_objects_around_the_bulk_threshold() {
    let kinds = [
        json!("s"),
        json!(7),
        json!(u64::MAX),
        json!(1.5),
        json!(true),
        json!(null),
        json!([1]),
        json!({"nested": 2.5}),
    ];
    for members in [11, 12, 40] {
        let document = Value::Object(
            (0..members)
                .map(|i| (format!("k{i}"), kinds[i % kinds.len()].clone()))
                .collect(),
        );

        assert_eq!(
            streamer_skeleton(&document),
            stream_skeleton(&document),
            "{members} members"
        );
    }
}

/// Documents shallower than the depth bound of either walk.
fn any_document() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        ((1_u64 << 63)..=u64::MAX).prop_map(Value::from),
        (-1.0e12..1.0e12_f64).prop_map(Value::from),
        Just(json!(1.0)),
        ".{0,8}".prop_map(Value::from),
    ];
    leaf.prop_recursive(6, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(".{0,6}", inner, 0..16)
                .prop_map(|members| Value::Object(members.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn priority_streamer_and_shared_skeleton_agree_on_any_document(document in any_document()) {
        let shared = skeleton(&JsonData::from(document.clone()), MAX_DESERIALIZE_DEPTH);

        prop_assert_eq!(
            streamer_skeleton(&document),
            serde_json::to_value(shared).expect("serializes")
        );
    }
}
