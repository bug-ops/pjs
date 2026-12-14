//! Bridge between the Rust implementation and the Lean reference model in `formal/`.
//!
//! The model never reads JSON numbers, so values cross the boundary in a tagged form that keeps
//! numbers as their `serde_json` text:
//! `["null"]`, `["bool",b]`, `["num",token]`, `["str",s]`, `["arr",[v..]]`, `["obj",[[k,v]..]]`.
//! Paths cross it as arrays of segments: a string is a key, an unsigned integer is an index.
//! The differential tests built on these codecs live in `tests/`.

use std::cmp::Ordering;
use std::collections::HashMap;

use pjson_rs_domain::{JsonData, JsonPath, PathSegment};
use serde_json::{Number, Value, json};

/// Why a JSON value is not the wire form of a value or of a path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// The JSON has another shape than the one required at this position.
    #[error("expected {expected}, got {found}")]
    Shape {
        /// The required shape.
        expected: &'static str,
        /// The offending JSON.
        found: String,
    },
    /// A number token is not the `serde_json` rendering of a finite double, an `i64` or a `u64`.
    #[error("invalid or non-canonical number token {0:?}")]
    Number(String),
    /// An object lists one key twice, which [`JsonData`] cannot keep.
    #[error("duplicate object key {0:?}")]
    DuplicateKey(String),
    /// An object key is listed after a greater one.
    #[error("object key {0:?} is out of order")]
    UnsortedKey(String),
    /// A path index does not fit the native `usize`.
    #[error("path index {0} does not fit usize")]
    Index(u64),
}

fn shape(expected: &'static str, found: &Value) -> DecodeError {
    DecodeError::Shape {
        expected,
        found: found.to_string(),
    }
}

/// Encodes `value` in the tagged wire form, with object members sorted by key bytes.
///
/// # Examples
///
/// ```
/// use pjs_formal_tests::encode;
/// use serde_json::json;
///
/// assert_eq!(encode(&json!([1.5])), json!(["arr", [["num", "1.5"]]]));
/// ```
pub fn encode(value: &Value) -> Value {
    match value {
        Value::Null => json!(["null"]),
        Value::Bool(b) => json!(["bool", b]),
        Value::Number(n) => json!(["num", n.to_string()]),
        Value::String(s) => json!(["str", s]),
        Value::Array(items) => json!(["arr", items.iter().map(encode).collect::<Vec<_>>()]),
        Value::Object(members) => {
            // Feature unification may turn on `preserve_order`, so the order is not assumed.
            let mut members: Vec<_> = members.iter().collect();
            members.sort_unstable_by_key(|(key, _)| *key);
            let members: Vec<_> = members
                .into_iter()
                .map(|(key, value)| json!([key, encode(value)]))
                .collect();
            json!(["obj", members])
        }
    }
}

/// Decodes the tagged wire form, accepting only what [`encode`] produces.
///
/// A number token with `.`, `e` or `E` is a float; any other is an integer. Strictness keeps a
/// non-canonical oracle output from decoding like the canonical one.
///
/// # Errors
///
/// Returns a [`DecodeError`] when `tagged` is not the wire form of a [`JsonData`].
///
/// # Examples
///
/// ```
/// use pjs_formal_tests::decode;
/// use pjson_rs_domain::JsonData;
/// use serde_json::json;
///
/// assert_eq!(decode(&json!(["num", "1"])), Ok(JsonData::Integer(1)));
/// assert!(decode(&json!(["num", "1e999"])).is_err());
/// ```
pub fn decode(tagged: &Value) -> Result<JsonData, DecodeError> {
    let error = || shape("a tagged value", tagged);
    let (tag, payload) = match tagged.as_array().map(Vec::as_slice) {
        Some([tag]) => (tag, None),
        Some([tag, payload]) => (tag, Some(payload)),
        _ => return Err(error()),
    };
    match (tag.as_str().ok_or_else(error)?, payload) {
        ("null", None) => Ok(JsonData::Null),
        ("bool", Some(Value::Bool(b))) => Ok(JsonData::Bool(*b)),
        ("num", Some(Value::String(token))) => decode_number(token),
        ("str", Some(Value::String(s))) => Ok(JsonData::String(s.clone())),
        ("arr", Some(Value::Array(items))) => items
            .iter()
            .map(decode)
            .collect::<Result<_, _>>()
            .map(JsonData::Array),
        ("obj", Some(Value::Array(members))) => decode_object(members),
        _ => Err(error()),
    }
}

fn decode_number(token: &str) -> Result<JsonData, DecodeError> {
    let number: Option<(JsonData, Number)> = if token.contains(['.', 'e', 'E']) {
        token
            .parse::<f64>()
            .ok()
            .and_then(|f| Some((JsonData::float(f).ok()?, Number::from_f64(f)?)))
    } else if let Ok(i) = token.parse::<i64>() {
        Some((JsonData::from(i), Number::from(i)))
    } else {
        token
            .parse::<u64>()
            .ok()
            .map(|u| (JsonData::from(u), Number::from(u)))
    };
    number
        .filter(|(_, canonical)| canonical.to_string() == token)
        .map(|(data, _)| data)
        .ok_or_else(|| DecodeError::Number(token.to_owned()))
}

fn decode_object(members: &[Value]) -> Result<JsonData, DecodeError> {
    let mut object = HashMap::with_capacity(members.len());
    let mut previous: Option<&String> = None;
    for member in members {
        let Some([Value::String(key), value]) = member.as_array().map(Vec::as_slice) else {
            return Err(shape("a [key, value] pair", member));
        };
        match previous.map(|previous| key.cmp(previous)) {
            Some(Ordering::Less) => return Err(DecodeError::UnsortedKey(key.clone())),
            Some(Ordering::Equal) => return Err(DecodeError::DuplicateKey(key.clone())),
            Some(Ordering::Greater) | None => {}
        }
        object.insert(key.clone(), decode(value)?);
        previous = Some(key);
    }
    Ok(JsonData::Object(object))
}

/// Encodes a path as its segment array.
///
/// # Examples
///
/// ```
/// use pjs_formal_tests::path_to_json;
/// use pjson_rs_domain::JsonPath;
/// use serde_json::json;
///
/// let path = JsonPath::root().append_key("a").append_index(0);
/// assert_eq!(path_to_json(&path), json!(["a", 0]));
/// ```
pub fn path_to_json(path: &JsonPath) -> Value {
    path.segments()
        .iter()
        .map(|segment| match segment {
            PathSegment::Key(key) => Value::from(key.as_str()),
            PathSegment::Index(index) => Value::from(*index),
        })
        .collect()
}

/// Decodes a segment array into a path.
///
/// # Errors
///
/// Returns a [`DecodeError`] when `json` is not an array of strings and unsigned integers, or an
/// index does not fit `usize`.
///
/// # Examples
///
/// ```
/// use pjs_formal_tests::path_from_json;
/// use serde_json::json;
///
/// assert_eq!(path_from_json(&json!(["a", 0])).map(|p| p.to_string()), Ok("$.a[0]".to_owned()));
/// assert!(path_from_json(&json!([-1])).is_err());
/// ```
pub fn path_from_json(json: &Value) -> Result<JsonPath, DecodeError> {
    let segments = json
        .as_array()
        .ok_or_else(|| shape("a segment array", json))?;
    segments
        .iter()
        .map(|segment| match segment {
            Value::String(key) => Ok(PathSegment::Key(key.clone())),
            other => {
                let index = other
                    .as_u64()
                    .ok_or_else(|| shape("a key or an index", other))?;
                usize::try_from(index)
                    .map(PathSegment::Index)
                    .map_err(|_| DecodeError::Index(index))
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map(JsonPath::from_segments)
}
