//! Client patch batches shared by the wall-clock and instruction-count benches.

use pjson_rs::domain::JsonPath;
use pjson_rs::infrastructure::websocket::WirePatch;
use serde_json::{Map, Value, json};

fn key_path(key: String) -> JsonPath {
    JsonPath::root().append_key(&key)
}

/// The `index`-th top-level member.
pub fn entry(index: usize) -> (String, Value) {
    (
        format!("key-{index}"),
        json!({"id": index, "label": "item", "tags": ["a", "b"]}),
    )
}

/// One `Set` per top-level key.
pub fn set_keys(count: usize) -> Vec<WirePatch> {
    (0..count)
        .map(|index| {
            let (key, value) = entry(index);
            WirePatch::Set {
                path: key_path(key),
                value,
            }
        })
        .collect()
}

/// One root `Merge` of `count` members.
pub fn merge_entries(count: usize) -> Vec<WirePatch> {
    let entries: Map<String, Value> = (0..count).map(entry).collect();
    vec![WirePatch::Merge {
        path: JsonPath::root(),
        entries,
    }]
}

/// One `Append` of `count` scalars.
pub fn append_values(count: usize) -> Vec<WirePatch> {
    let init = WirePatch::Set {
        path: key_path("list".into()),
        value: json!([]),
    };
    let values = (0..count).map(|index| json!(index)).collect();
    let append = WirePatch::Append {
        path: key_path("list".into()),
        values,
    };
    vec![init, append]
}

/// `count` string chunks appended one by one.
pub fn append_str_chunks(count: usize) -> Vec<WirePatch> {
    let init = WirePatch::Set {
        path: key_path("text".into()),
        value: json!(""),
    };
    let chunks = (0..count).map(|_| WirePatch::AppendStr {
        path: key_path("text".into()),
        text: "chunk ".into(),
    });
    std::iter::once(init).chain(chunks).collect()
}
