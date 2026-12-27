//! Documents shared by the wall-clock and instruction-count benches.

use serde_json::{Map, Value, json};

/// One object with `leaves` scalar values.
pub fn wide_document(leaves: usize) -> Value {
    Value::Object(
        (0..leaves)
            .map(|i| (format!("field_{i}"), json!(i)))
            .collect::<Map<_, _>>(),
    )
}

/// A chain of `levels` nested objects.
pub fn deep_document(levels: usize) -> Value {
    (0..levels).fold(
        json!({"id": 1, "name": "leaf"}),
        |inner, level| json!({"level": level, "id": level, "child": inner}),
    )
}
