//! Skeleton transform shared by `Stream`, `PriorityStreamer` and the WebAssembly bindings.
//!
//! A skeleton keeps the object shape of a document and replaces every leaf with
//! a placeholder, so a client can lay out the result before the values arrive.

use crate::value_objects::{FiniteF64, JsonData};
use std::collections::HashMap;

/// The kind of an object member that a skeleton replaces instead of descending into.
///
/// Holds the placeholder rule for both document types, [`JsonData`] and
/// [`serde_json::Value`], so that planners over either one send the same
/// skeleton. Every value but an object is a leaf.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::services::LeafKind;
/// use pjson_rs_domain::value_objects::JsonData;
///
/// let kind = LeafKind::from_value(&serde_json::json!(1.5));
///
/// assert_eq!(kind, Some(LeafKind::Float));
/// assert_eq!(LeafKind::from_data(&JsonData::Integer(7)), Some(LeafKind::Integer));
/// assert_eq!(LeafKind::from_value(&serde_json::json!({})), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeafKind {
    /// JSON `null`.
    Null,
    /// A boolean.
    Bool,
    /// A number without a fraction or exponent, of any width.
    Integer,
    /// A floating point number.
    Float,
    /// A string.
    String,
    /// An array, whatever it holds.
    Array,
}

impl LeafKind {
    /// The kind of `data`, or `None` for an object.
    pub fn from_data(data: &JsonData) -> Option<Self> {
        match data {
            JsonData::Null => Some(Self::Null),
            JsonData::Bool(_) => Some(Self::Bool),
            JsonData::Integer(_) | JsonData::LargeUnsigned(_) => Some(Self::Integer),
            JsonData::Float(_) => Some(Self::Float),
            JsonData::String(_) => Some(Self::String),
            JsonData::Array(_) => Some(Self::Array),
            JsonData::Object(_) => None,
        }
    }

    /// The kind of `value`, or `None` for an object.
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        use serde_json::Value;

        match value {
            Value::Null => Some(Self::Null),
            Value::Bool(_) => Some(Self::Bool),
            Value::Number(number) if number.is_f64() => Some(Self::Float),
            Value::Number(_) => Some(Self::Integer),
            Value::String(_) => Some(Self::String),
            Value::Array(_) => Some(Self::Array),
            Value::Object(_) => None,
        }
    }

    /// The value a skeleton holds in place of a leaf of this kind.
    pub fn placeholder(self) -> JsonData {
        match self {
            Self::Null | Self::String => JsonData::Null,
            Self::Bool => JsonData::Bool(false),
            Self::Integer => JsonData::Integer(0),
            Self::Float => JsonData::Float(FiniteF64::ZERO),
            Self::Array => JsonData::Array(Vec::new()),
        }
    }
}

/// Build the skeleton of `data`, descending at most `max_depth` object levels.
///
/// The root is at depth 0. Object members that are not objects become their
/// [`LeafKind::placeholder`]: string and null become `null`, integer `0`, float
/// `0.0`, bool `false`, array `[]`. An object at depth `max_depth` or deeper
/// becomes `null`, which bounds the recursion for any input. A root scalar
/// becomes `null` and a root array `[]`.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::services::skeleton;
/// use pjson_rs_domain::value_objects::JsonData;
///
/// let data = JsonData::from(serde_json::json!({"id": 7, "ratio": 1.5, "name": "ada"}));
/// let expected = JsonData::from(serde_json::json!({"id": 0, "ratio": 0.0, "name": null}));
///
/// assert_eq!(skeleton(&data, 64), expected);
/// ```
pub fn skeleton(data: &JsonData, max_depth: usize) -> JsonData {
    skeleton_at(data, 0, max_depth)
}

fn skeleton_at(data: &JsonData, depth: usize, max_depth: usize) -> JsonData {
    if depth >= max_depth {
        return JsonData::Null;
    }
    match data {
        JsonData::Object(map) => JsonData::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), member_placeholder(value, depth, max_depth)))
                .collect::<HashMap<_, _>>(),
        ),
        JsonData::Array(_) => JsonData::Array(Vec::new()),
        _ => JsonData::Null,
    }
}

fn member_placeholder(value: &JsonData, depth: usize, max_depth: usize) -> JsonData {
    LeafKind::from_data(value).map_or_else(
        || skeleton_at(value, depth + 1, max_depth),
        LeafKind::placeholder,
    )
}
