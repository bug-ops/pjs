//! Acceptance tests for #885 (each value delivered once) and #886 (the skeleton
//! holds no withheld value), through the JavaScript-facing `generateFrames`.
//! Run with `wasm-pack test --node crates/pjs-wasm`.

#![cfg(target_arch = "wasm32")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use pjs_wasm::PjsParser;
use serde_json::{Value, json};
use wasm_bindgen_test::wasm_bindgen_test;

fn frames(input: &Value, min_priority: u8) -> Value {
    let result = PjsParser::new()
        .generate_frames(&input.to_string(), min_priority)
        .expect("frames");
    let text: String = js_sys::JSON::stringify(&result)
        .expect("serializable")
        .into();
    serde_json::from_str(&text).expect("frame array")
}

/// Every value of a `"path"` member anywhere under `value`.
fn paths(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (name, child) in map {
                if name == "path"
                    && let Some(path) = child.as_str()
                {
                    found.push(path.to_owned());
                }
                paths(child, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| paths(item, found)),
        Value::String(text) => {
            if let Ok(nested @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(text) {
                paths(&nested, found);
            }
        }
        _ => {}
    }
}

#[wasm_bindgen_test]
fn test_generate_frames_sends_each_nested_value_once() {
    let mut found = Vec::new();

    paths(
        &frames(&json!({"id": 1, "u": {"name": "a"}}), 1),
        &mut found,
    );

    found.sort_unstable();
    assert_eq!(found, ["$.id", "$.u.name"]);
}

#[wasm_bindgen_test]
fn test_generate_frames_skeleton_omits_values_below_the_threshold() {
    let input = json!({
        "id": 1, "price": 42, "is_admin": true, "ratio": 1.5, "label": "x", "tags": ["t"]
    });

    let frames = frames(&input, 100);

    assert_eq!(frames[0]["frame_type"], "Skeleton", "{frames}");
    let skeleton: Option<Vec<&String>> = frames[0]["payload"]
        .as_object()
        .map(|members| members.keys().collect());
    assert_eq!(skeleton, Some(vec![&"id".to_owned()]), "{frames}");
    let mut found = Vec::new();
    paths(&frames, &mut found);
    assert_eq!(found, ["$.id"], "{frames}");
}
