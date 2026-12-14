//! Fixed inputs that reach, on every run, each branch the coverage requirements name.

use pjs_formal_tests::encode;
use serde_json::{Map, Value, json};

use super::generators::table;

/// `apply_set`: success at the root and below it, and each error kind.
pub fn apply_set() -> Vec<Value> {
    let state = encode(&json!({"a": {"b": 1}, "l": [0]}));
    [
        json!([]),
        json!(["a", "b"]),
        json!(["x", "b"]),
        json!(["l", 1]),
        json!(["a", "b", "c"]),
        json!(["a", 0]),
    ]
    .into_iter()
    .map(|path| json!({ "state": state, "path": path, "value": encode(&json!(2)) }))
    .collect()
}

/// An object chain deeper than the depth cap.
fn deep() -> Value {
    (0..70).fold(json!(1), |inner, _| {
        Value::Object(Map::from_iter([("n".to_owned(), inner)]))
    })
}

/// `skeleton`: depth zero, truncation, a depth above the cap and an array root.
pub fn skeleton() -> Vec<Value> {
    [
        (json!({"a": 1}), 0),
        (json!({"a": {"b": {}}}), 1),
        (deep(), 100),
        (json!([1]), 64),
    ]
    .into_iter()
    .map(|(data, max_depth)| json!({ "data": encode(&data), "max_depth": max_depth }))
    .collect()
}

fn plan_input(data: &Value, threshold: u8, max_depth: u64) -> Value {
    let mut input = json!({
        "data": encode(data),
        "overrides": {"a": 80, "b": 80, "c": 50},
        "threshold": threshold,
        "max_depth": max_depth,
    });
    input["table"] = table(&input);
    input
}

fn flat() -> Value {
    json!({"a": 1, "b": 2, "c": 3})
}

/// `plan`: nothing, part and all withheld, tied and distinct ranks, and the depth cap.
pub fn plan() -> Vec<Value> {
    vec![
        plan_input(&flat(), 1, 64),
        plan_input(&flat(), 80, 64),
        plan_input(&flat(), 255, 64),
        plan_input(&deep(), 1, 100),
    ]
}

/// `reconstruct`: reordered full and partial deliveries, with and without withholding, and a
/// patch at the depth cap.
pub fn reconstruct() -> Vec<Value> {
    [
        (plan_input(&flat(), 1, 64), json!([2, 0, 1])),
        (plan_input(&flat(), 1, 64), json!([1, 0])),
        (plan_input(&flat(), 80, 64), json!([1, 0])),
        (plan_input(&deep(), 1, 100), json!([0])),
    ]
    .into_iter()
    .map(|(mut input, order)| {
        input["order"] = order;
        input
    })
    .collect()
}

/// `chunk`: no patches, one per chunk, a short last chunk and fewer chunks than allowed.
pub fn chunk() -> Vec<Value> {
    [(0, 1), (3, 3), (3, 2), (4, 3)]
        .into_iter()
        .map(|(count, max_frames)| {
            let patches: Vec<_> = ["a", "b", "c", "d"]
                .into_iter()
                .take(count)
                .map(|key| json!([[key], encode(&json!(null)), 50]))
                .collect();
            json!({ "patches": patches, "max_frames": max_frames })
        })
        .collect()
}

/// `frames`: no patch frame, several, and one ranked above the skeleton.
pub fn frames() -> Vec<Value> {
    [(json!({"c": 50}), 255), (json!({"a": 255, "c": 50}), 1)]
        .into_iter()
        .map(|(overrides, threshold)| {
            let mut input = json!({
                "data": encode(&flat()),
                "overrides": overrides,
                "threshold": threshold,
                "max_frames": 3,
            });
            input["table"] = table(&input);
            input
        })
        .collect()
}
