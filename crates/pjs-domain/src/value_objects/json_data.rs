//! Domain-specific JSON data value object
//!
//! Provides a Clean Architecture compliant representation of JSON data
//! without depending on external serialization libraries in the domain layer.

use crate::{DomainError, DomainResult};
use serde::de::{
    Deserialize, DeserializeSeed, Deserializer, Error as DeError, MapAccess, SeqAccess, Visitor,
};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use std::{cell::Cell, collections::HashMap, fmt};

/// Domain-specific representation of JSON-like data
/// This replaces serde_json::Value to maintain Clean Architecture principles
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonData {
    #[default]
    /// Null value
    Null,
    /// Boolean value
    Bool(bool),
    /// Integer value
    Integer(i64),
    /// Integer above `i64::MAX`, kept exact (e.g. 64-bit ids and hashes)
    LargeUnsigned(LargeUnsigned),
    /// Finite float value
    Float(FiniteF64),
    /// String value
    String(String),
    /// Array of JsonData values
    Array(Vec<JsonData>),
    /// Object with string keys and JsonData values
    Object(HashMap<String, JsonData>),
}

/// A `u64` strictly greater than `i64::MAX`.
///
/// The lower bound gives every integer exactly one [`JsonData`] representation,
/// so derived equality and hashing stay correct.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::value_objects::{JsonData, LargeUnsigned};
///
/// assert_eq!(LargeUnsigned::try_from(u64::MAX).unwrap().get(), u64::MAX);
/// assert!(LargeUnsigned::try_from(1_u64).is_err());
/// assert_eq!(JsonData::from(1_u64), JsonData::Integer(1));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LargeUnsigned(u64);

impl LargeUnsigned {
    /// The wrapped value.
    pub fn get(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for LargeUnsigned {
    type Error = DomainError;

    fn try_from(value: u64) -> DomainResult<Self> {
        if i64::try_from(value).is_ok() {
            return Err(DomainError::InvalidInput(format!(
                "{value} fits in i64 and is not a large unsigned integer"
            )));
        }
        Ok(Self(value))
    }
}

/// Error returned when a NaN or infinite `f64` is offered as a JSON number.
///
/// JSON (RFC 8259 §6) has no representation for non-finite numbers.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::value_objects::{FiniteF64, NonFiniteFloat};
///
/// assert_eq!(FiniteF64::try_from(f64::NAN), Err(NonFiniteFloat));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("JSON does not support NaN or infinite float values (RFC 8259 §6)")]
pub struct NonFiniteFloat;

impl From<NonFiniteFloat> for DomainError {
    fn from(err: NonFiniteFloat) -> Self {
        Self::InvalidInput(err.to_string())
    }
}

/// An `f64` that is neither NaN nor infinite.
///
/// The finiteness invariant makes `Eq` and `Hash` sound: equality compares the
/// bit patterns with `-0.0` folded into `0.0`, and equal values hash equally.
/// [`Display`](fmt::Display) prints exactly what `serde_json` serializes for the
/// value, so the text parses back as a float and not as an integer.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::value_objects::FiniteF64;
///
/// let one = FiniteF64::try_from(1.0).unwrap();
/// assert_eq!(one.get(), 1.0);
/// assert_eq!(one.to_string(), "1.0");
/// assert_eq!(FiniteF64::try_from(0.0), FiniteF64::try_from(-0.0));
/// assert!(FiniteF64::try_from(f64::INFINITY).is_err());
/// ```
#[derive(Debug, Clone, Copy)]
pub struct FiniteF64(f64);

impl FiniteF64 {
    /// Positive zero.
    pub const ZERO: Self = Self(0.0);

    /// The wrapped value, bit for bit as it was supplied.
    pub const fn get(self) -> f64 {
        self.0
    }

    fn canonical_bits(self) -> u64 {
        if self.0 == 0.0 {
            0.0_f64.to_bits()
        } else {
            self.0.to_bits()
        }
    }
}

impl TryFrom<f64> for FiniteF64 {
    type Error = NonFiniteFloat;

    fn try_from(value: f64) -> Result<Self, NonFiniteFloat> {
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err(NonFiniteFloat)
        }
    }
}

impl PartialEq for FiniteF64 {
    fn eq(&self, other: &Self) -> bool {
        self.canonical_bits() == other.canonical_bits()
    }
}

impl Eq for FiniteF64 {}

impl std::hash::Hash for FiniteF64 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.canonical_bits().hash(state);
    }
}

impl fmt::Display for FiniteF64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&serde_json::to_string(&self.0).map_err(|_| fmt::Error)?)
    }
}

impl JsonData {
    /// Create a new null value
    pub fn null() -> Self {
        Self::Null
    }

    /// Create a new boolean value
    pub fn bool(value: bool) -> Self {
        Self::Bool(value)
    }

    /// Create a new integer value
    pub fn integer(value: i64) -> Self {
        Self::Integer(value)
    }

    /// Create a new float value.
    ///
    /// Returns `Err` when `value` is NaN or infinite. JSON (RFC 8259 §6) does not
    /// allow non-finite numbers, so a `JsonData` containing one could never be
    /// serialized to valid JSON.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs_domain::value_objects::JsonData;
    ///
    /// assert!(JsonData::float(3.14).is_ok());
    /// assert!(JsonData::float(f64::NAN).is_err());
    /// assert!(JsonData::float(f64::INFINITY).is_err());
    /// ```
    pub fn float(value: f64) -> DomainResult<Self> {
        Ok(Self::Float(FiniteF64::try_from(value)?))
    }

    /// Create a new string value
    pub fn string<S: Into<String>>(value: S) -> Self {
        Self::String(value.into())
    }

    /// Create a new array value
    pub fn array(values: Vec<JsonData>) -> Self {
        Self::Array(values)
    }

    /// Create a new object value
    pub fn object(values: HashMap<String, JsonData>) -> Self {
        Self::Object(values)
    }

    /// Check if value is null
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Check if value is boolean
    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    /// Check if value is integer
    pub fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(_) | Self::LargeUnsigned(_))
    }

    /// Check if value is float
    pub fn is_float(&self) -> bool {
        matches!(self, Self::Float(_))
    }

    /// Check if value is number (integer or float)
    pub fn is_number(&self) -> bool {
        self.is_integer() || self.is_float()
    }

    /// Check if value is string
    pub fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    /// Check if value is array
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    /// Check if value is object
    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    /// Get boolean value if this is a boolean
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Get integer value if this is an integer
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(i) => Some(*i),
            _ => None,
        }
    }

    /// Get the value as `u64` if this is a non-negative integer
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Integer(i) => u64::try_from(*i).ok(),
            Self::LargeUnsigned(u) => Some(u.get()),
            _ => None,
        }
    }

    /// Get the value as `f64` if this is a number.
    ///
    /// Lossy for integers beyond 2^53; use [`Self::as_i64`] or [`Self::as_u64`]
    /// when the exact value matters.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(f.get()),
            Self::Integer(i) => Some(*i as f64),
            Self::LargeUnsigned(u) => Some(u.get() as f64),
            _ => None,
        }
    }

    /// Get string value if this is a string
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    /// Get array value if this is an array
    pub fn as_array(&self) -> Option<&Vec<JsonData>> {
        match self {
            Self::Array(arr) => Some(arr),
            _ => None,
        }
    }

    /// Get mutable array value if this is an array
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<JsonData>> {
        match self {
            Self::Array(arr) => Some(arr),
            _ => None,
        }
    }

    /// Get object value if this is an object
    pub fn as_object(&self) -> Option<&HashMap<String, JsonData>> {
        match self {
            Self::Object(obj) => Some(obj),
            _ => None,
        }
    }

    /// Get mutable object value if this is an object
    pub fn as_object_mut(&mut self) -> Option<&mut HashMap<String, JsonData>> {
        match self {
            Self::Object(obj) => Some(obj),
            _ => None,
        }
    }

    /// Get value by key (if this is an object)
    pub fn get(&self, key: &str) -> Option<&JsonData> {
        match self {
            Self::Object(obj) => obj.get(key),
            _ => None,
        }
    }

    /// Get nested value by path (dot notation)
    pub fn path(&self, path: &str) -> Option<&JsonData> {
        let parts: Vec<&str> = path.split('.').collect();
        let mut current = self;

        for part in parts {
            match current {
                Self::Object(obj) => {
                    current = obj.get(part)?;
                }
                _ => return None,
            }
        }

        Some(current)
    }

    /// Set nested value by path (dot notation)
    pub fn set_path(&mut self, path: &str, value: JsonData) -> bool {
        let parts: Vec<&str> = path.split('.').collect();
        if parts.is_empty() {
            return false;
        }

        if parts.len() == 1 {
            if let Self::Object(obj) = self {
                obj.insert(parts[0].to_string(), value);
                return true;
            }
            return false;
        }

        // Navigate to parent and create intermediate objects if needed
        let mut current = self;
        for part in &parts[..parts.len() - 1] {
            match current {
                Self::Object(obj) => {
                    current = obj
                        .entry(part.to_string())
                        .or_insert_with(|| Self::object(HashMap::new()));
                }
                _ => return false,
            }
        }

        // Set final value
        if let Self::Object(obj) = current {
            obj.insert(parts[parts.len() - 1].to_string(), value);
            true
        } else {
            false
        }
    }

    /// Upper estimate of the memory this value occupies: its own size and
    /// every heap allocation below it, counted by capacity and with an
    /// allocator overhead each.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs_domain::value_objects::JsonData;
    ///
    /// let numbers = JsonData::array(vec![JsonData::integer(1); 100]);
    /// assert!(numbers.memory_size() >= 100 * size_of::<JsonData>());
    /// ```
    pub fn memory_size(&self) -> usize {
        // No value nests `usize::MAX` deep, so the walk always completes.
        self.heap_sizes_within(usize::MAX)
            .map_or(usize::MAX, |heap| {
                size_of::<Self>().saturating_add(heap.held)
            })
    }

    /// Both heap estimates below a value whose arrays and objects nest at most
    /// `levels` deep, taken in one walk; `None` for a deeper one. Recurses at
    /// most `levels + 1` levels, however deep the value is.
    pub(crate) fn heap_sizes_within(&self, levels: usize) -> Option<HeapSizes> {
        match self {
            Self::String(text) => Some(HeapSizes::of_text(text)),
            Self::Array(items) => {
                let below = levels.checked_sub(1)?;
                let bytes =
                    |capacity: usize| allocation_size(capacity.saturating_mul(size_of::<Self>()));
                let own = HeapSizes {
                    held: bytes(items.capacity()),
                    deserialized: bytes(array_capacity(items.len())),
                };
                items.iter().try_fold(own, |total, item| {
                    Some(total.plus(item.child_heap_sizes(below)?))
                })
            }
            Self::Object(map) => {
                let below = levels.checked_sub(1)?;
                let bytes =
                    |capacity| allocation_size(table_size(capacity, size_of::<(String, Self)>()));
                let own = HeapSizes {
                    held: bytes(map.capacity()),
                    // The table for `len` entries is the one the visitor grows to.
                    deserialized: bytes(map.len()),
                };
                map.iter().try_fold(own, |total, (key, value)| {
                    let entry = HeapSizes::of_text(key).plus(value.child_heap_sizes(below)?);
                    Some(total.plus(entry))
                })
            }
            Self::Null
            | Self::Bool(_)
            | Self::Integer(_)
            | Self::LargeUnsigned(_)
            | Self::Float(_) => Some(HeapSizes::default()),
        }
    }

    /// [`Self::heap_sizes_within`] of an item of a container. Answering for a
    /// scalar without a call keeps the walk of a large array flat.
    #[inline(always)]
    fn child_heap_sizes(&self, levels: usize) -> Option<HeapSizes> {
        match self {
            Self::Null
            | Self::Bool(_)
            | Self::Integer(_)
            | Self::LargeUnsigned(_)
            | Self::Float(_) => Some(HeapSizes::default()),
            Self::String(_) | Self::Array(_) | Self::Object(_) => self.heap_sizes_within(levels),
        }
    }
}

/// Upper estimates of the heap below a [`JsonData`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HeapSizes {
    /// With the capacities the value has now.
    pub(crate) held: usize,
    /// What [`Deserialize`] charges for the value when it is read back,
    /// whatever built it and whatever format carries it.
    pub(crate) deserialized: usize,
}

impl HeapSizes {
    fn of_text(text: &String) -> Self {
        Self {
            held: allocation_size(text.capacity()),
            deserialized: allocation_size(text.len()),
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            held: self.held.saturating_add(other.held),
            deserialized: self.deserialized.saturating_add(other.deserialized),
        }
    }
}

/// Capacity of a deserialized array of `len` items: the visitor grows it from
/// empty through these sizes, so it does not depend on the input's format.
fn array_capacity(len: usize) -> usize {
    match len {
        0 => 0,
        len => len.next_power_of_two().max(4),
    }
}

/// Upper estimate of what the allocator takes for a request of `bytes`: a
/// header's worth more, in multiples of 16.
pub(crate) fn allocation_size(bytes: usize) -> usize {
    if bytes == 0 {
        0
    } else {
        bytes.saturating_add(31) & !15
    }
}

/// Bytes a `HashMap` of `capacity` entries requests: a power of two of buckets
/// filled to 7/8, one control byte per bucket and a trailing control group.
pub(crate) fn table_size(capacity: usize, entry: usize) -> usize {
    if capacity == 0 {
        return 0;
    }
    let buckets = capacity
        .saturating_mul(8)
        .div_ceil(7)
        .next_power_of_two()
        .max(4);
    buckets.saturating_mul(entry + 1).saturating_add(16)
}

/// Writes `s` as a quoted, escaped JSON string, matching the `Serialize` output.
fn write_json_str(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str(&serde_json::to_string(s).map_err(|_| fmt::Error)?)
}

impl fmt::Display for JsonData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => write!(f, "null"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Integer(i) => write!(f, "{i}"),
            Self::LargeUnsigned(u) => write!(f, "{}", u.get()),
            Self::Float(float_val) => write!(f, "{float_val}"),
            Self::String(s) => write_json_str(f, s),
            Self::Array(arr) => {
                write!(f, "[")?;
                for (i, item) in arr.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Self::Object(obj) => {
                write!(f, "{{")?;
                for (i, (key, value)) in obj.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write_json_str(f, key)?;
                    write!(f, ":{value}")?;
                }
                write!(f, "}}")
            }
        }
    }
}

impl std::hash::Hash for JsonData {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            Self::Null => 0u8.hash(state),
            Self::Bool(b) => {
                1u8.hash(state);
                b.hash(state);
            }
            Self::Integer(i) => {
                2u8.hash(state);
                i.hash(state);
            }
            Self::Float(f) => {
                3u8.hash(state);
                f.hash(state);
            }
            Self::String(s) => {
                4u8.hash(state);
                s.hash(state);
            }
            Self::Array(arr) => {
                5u8.hash(state);
                arr.hash(state);
            }
            Self::Object(obj) => {
                6u8.hash(state);
                // HashMap doesn't have deterministic iteration order,
                // so we need to sort keys for consistent hashing
                let mut pairs: Vec<_> = obj.iter().collect();
                pairs.sort_by_key(|(k, _)| *k);
                pairs.hash(state);
            }
            Self::LargeUnsigned(u) => {
                7u8.hash(state);
                u.hash(state);
            }
        }
    }
}

impl From<bool> for JsonData {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for JsonData {
    fn from(value: i64) -> Self {
        Self::Integer(value)
    }
}

impl From<u64> for JsonData {
    fn from(value: u64) -> Self {
        match i64::try_from(value) {
            Ok(i) => Self::Integer(i),
            Err(_) => Self::LargeUnsigned(LargeUnsigned(value)),
        }
    }
}

impl From<String> for JsonData {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for JsonData {
    fn from(value: &str) -> Self {
        Self::String(value.to_string())
    }
}

impl From<Vec<JsonData>> for JsonData {
    fn from(value: Vec<JsonData>) -> Self {
        Self::Array(value)
    }
}

impl From<HashMap<String, JsonData>> for JsonData {
    fn from(value: HashMap<String, JsonData>) -> Self {
        Self::Object(value)
    }
}

impl From<serde_json::Value> for JsonData {
    fn from(value: serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Integer(i)
                } else if let Some(u) = n.as_u64() {
                    Self::from(u)
                } else {
                    n.as_f64()
                        .and_then(|f| FiniteF64::try_from(f).ok())
                        .map_or(Self::Float(FiniteF64::ZERO), Self::Float)
                }
            }
            serde_json::Value::String(s) => Self::String(s),
            serde_json::Value::Array(arr) => {
                let converted: Vec<JsonData> = arr.into_iter().map(JsonData::from).collect();
                Self::Array(converted)
            }
            serde_json::Value::Object(obj) => {
                let converted: HashMap<String, JsonData> = obj
                    .into_iter()
                    .map(|(k, v)| (k, JsonData::from(v)))
                    .collect();
                Self::Object(converted)
            }
        }
    }
}

/// Serializes [`JsonData`] as a plain JSON value rather than as a Rust enum
/// (which would wrap every non-unit variant in a `{"VariantName": ...}`
/// tag). This keeps the wire representation identical to what a client
/// actually sent, and symmetric with the [`Deserialize`] impl below, which
/// expects plain JSON on the way in.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::value_objects::JsonData;
/// use std::collections::HashMap;
///
/// let data = JsonData::object(HashMap::from([
///     ("a".to_string(), JsonData::integer(1)),
/// ]));
/// assert_eq!(serde_json::to_string(&data).unwrap(), r#"{"a":1}"#);
/// ```
impl Serialize for JsonData {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            JsonData::Null => serializer.serialize_unit(),
            JsonData::Bool(b) => serializer.serialize_bool(*b),
            JsonData::Integer(i) => serializer.serialize_i64(*i),
            JsonData::LargeUnsigned(u) => serializer.serialize_u64(u.get()),
            JsonData::Float(f) => serializer.serialize_f64(f.get()),
            JsonData::String(s) => serializer.serialize_str(s),
            JsonData::Array(arr) => {
                let mut seq = serializer.serialize_seq(Some(arr.len()))?;
                for item in arr {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            JsonData::Object(obj) => {
                let mut map = serializer.serialize_map(Some(obj.len()))?;
                for (key, value) in obj {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

/// Deserializes JSON input directly into [`JsonData`], skipping the
/// intermediate `serde_json::Value` tree that `From<serde_json::Value>`
/// would otherwise require building and then walking a second time.
///
/// The implementation drives a [`Visitor`] through
/// [`Deserializer::deserialize_any`], so it works with any self-describing
/// format (not just `serde_json`) and constructs each [`JsonData`] variant
/// in a single pass over the input.
///
/// # Errors
///
/// Besides malformed input and non-finite floats, a value nested deeper than
/// [`MAX_DESERIALIZE_DEPTH`] or needing more memory than
/// [`MAX_DESERIALIZE_BYTES`] is rejected.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::value_objects::JsonData;
///
/// let data: JsonData = serde_json::from_str(r#"{"a": 1, "b": [true, null]}"#).unwrap();
/// assert!(data.is_object());
/// assert_eq!(data.get("a").and_then(JsonData::as_i64), Some(1));
/// ```
impl<'de> Deserialize<'de> for JsonData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        JsonDataVisitor {
            depth: 0,
            max_depth: MAX_DESERIALIZE_DEPTH,
            budget: &DecodeBudget::new(MAX_DESERIALIZE_BYTES),
        }
        .deserialize(deserializer)
    }
}

/// Levels a patch frame's payload nests a value below: the payload object, its
/// patch list and the patch.
const PATCH_ENVELOPE_DEPTH: usize = 3;

impl JsonData {
    /// Deserializes a frame payload, which is built from an accepted document
    /// and must therefore always decode.
    ///
    /// It nests [`PATCH_ENVELOPE_DEPTH`] levels deeper than a document, and its
    /// memory has no limit: patches repeat their paths, so no multiple of the
    /// document's size covers it.
    pub(crate) fn deserialize_payload<'de, D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        JsonDataVisitor {
            depth: 0,
            max_depth: MAX_DESERIALIZE_DEPTH + PATCH_ENVELOPE_DEPTH,
            budget: &DecodeBudget::new(usize::MAX),
        }
        .deserialize(deserializer)
    }
}

/// Maximum container nesting depth accepted when deserializing [`JsonData`].
///
/// `JsonData::deserialize` drives a recursive [`Visitor`] through
/// [`Deserializer::deserialize_any`], so nesting depth in the input maps
/// one-to-one onto stack frames and onto retained per-level preallocations.
/// Without a bound, a few bytes of nested container headers in a
/// length-prefixed self-describing format (MessagePack, CBOR) exhaust the
/// stack (CWE-674) and amplify retained allocation (CWE-789).
///
/// Set to 64, matching `pjson_rs::config::security::JsonLimits`' `max_depth`
/// default. The constant cannot be shared, because the dependency direction
/// is `pjs-core` -> `pjs-domain`, not the reverse; it is `pub` (re-exported at
/// the crate root) so callers configuring their own limits can stay in sync
/// with it rather than duplicating the value blindly. If this value changes,
/// update it alongside the guarding tests in `pjson-rs`'s
/// `config::security::tests` (`test_max_deserialize_depth_matches_domain_guard_defaults`,
/// `test_jiter_config_default_max_depth_matches_domain_guard`) and `pjs-wasm`'s
/// `security::tests::test_default_max_depth_matches_domain_guard`.
///
/// The bound is per `deserialize` call, like [`MAX_DESERIALIZE_BYTES`], which
/// limits the memory of the value.
pub const MAX_DESERIALIZE_DEPTH: usize = 64;

/// Most heap bytes one [`JsonData`] may take when it is deserialized, counted
/// as [`JsonData::memory_size`] counts them.
///
/// A decoded value can take over 100 times the memory of its text, so a limit
/// on the input length alone does not bound it. Containers are charged before
/// they allocate, keys and owned strings right after. A repeated object key is
/// charged every time; otherwise the charge depends only on the content, not on
/// the format or on how the serialized value was built, and
/// [`SourceDocument::deserialized_bytes`](crate::entities::SourceDocument::deserialized_bytes)
/// tells it in advance.
///
/// The limit is not a ceiling on the heap: while a container grows, its old
/// allocation exists beside the new one and is not counted, so one call may
/// briefly use up to half as much again.
///
/// The bound is per `deserialize` call, not per process: a server accepting
/// concurrent requests must still bound how many documents it decodes at once.
///
/// The payload of a decoded [`Frame`](crate::entities::Frame) is not limited.
pub const MAX_DESERIALIZE_BYTES: usize = 128 * 1024 * 1024;

/// Heap bytes the value being deserialized may still take.
struct DecodeBudget {
    limit: usize,
    left: Cell<usize>,
}

impl DecodeBudget {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            left: Cell::new(limit),
        }
    }

    fn charge<E: DeError>(&self, bytes: usize) -> Result<(), E> {
        let left = self.left.get().checked_sub(bytes).ok_or_else(|| {
            E::custom(format_args!(
                "JSON value needs more than {} bytes of memory",
                self.limit
            ))
        })?;
        self.left.set(left);
        Ok(())
    }

    /// Charges what growing an array from `capacity` to `grown` items allocates.
    fn charge_array<E: DeError>(&self, capacity: usize, grown: usize) -> Result<(), E> {
        let bytes = |items: usize| allocation_size(items.saturating_mul(size_of::<JsonData>()));
        self.charge(bytes(grown) - bytes(capacity))
    }

    /// Charges what growing an object from `capacity` to `grown` entries allocates.
    fn charge_object<E: DeError>(&self, capacity: usize, grown: usize) -> Result<(), E> {
        let bytes = |entries| allocation_size(table_size(entries, size_of::<(String, JsonData)>()));
        self.charge(bytes(grown) - bytes(capacity))
    }
}

/// Upper bound, in bytes of `Element`s, on the *element count* a single
/// `size_hint()`-driven preallocation may claim before any element has
/// actually been read from the input.
///
/// This bounds `capacity * size_of::<Element>()`, not the resulting
/// allocation's actual byte size — a `HashMap::with_capacity` call fed this
/// count can still allocate a larger backing table once load-factor and
/// power-of-two bucket rounding are applied (e.g. ~2.65 MiB observed for a
/// 1 MiB-worth-of-elements `HashMap<String, JsonData>` capacity), same as
/// with `serde`'s own equivalent cap.
///
/// Loosely follows the cap `serde`'s own container `Deserialize` impls use
/// via `serde::__private::size_hint::cautious` — that path is not stable
/// public API, so an equivalent bound is reimplemented here. This
/// implementation intentionally diverges for zero-sized `Element`s: `serde`
/// returns 0 (no cap needed, a ZST allocates no memory regardless of count),
/// while this returns `MAX_PREALLOC_BYTES` (harmless for the `Element`
/// types actually used by this module's visitors, both well over one byte).
const MAX_PREALLOC_BYTES: usize = 1024 * 1024;

/// Caps a deserializer-supplied `size_hint()` so a preallocation can never
/// claim more than [`MAX_PREALLOC_BYTES`] worth of `Element`s.
///
/// For length-prefixed self-describing formats (MessagePack, CBOR, etc.)
/// `size_hint()` reflects a value read directly from untrusted input before
/// any element is validated; using it unbounded lets a few bytes of input
/// claim an arbitrarily large allocation (CWE-789).
fn cautious_capacity<Element>(hint: Option<usize>) -> usize {
    match hint {
        Some(hint) => hint.min(MAX_PREALLOC_BYTES / size_of::<Element>().max(1)),
        None => 0,
    }
}

/// Carries the nesting depth and the memory budget through a recursive descent.
///
/// `Deserialize::deserialize` takes no state, so a nested `next_element()`
/// would restart at depth 0 with a fresh budget. As a [`DeserializeSeed`],
/// serde's way to thread state, the visitor hands both to every nested value.
#[derive(Clone, Copy)]
struct JsonDataVisitor<'b> {
    depth: usize,
    max_depth: usize,
    budget: &'b DecodeBudget,
}

impl JsonDataVisitor<'_> {
    /// Descends one container level, or rejects once the depth bound is hit.
    fn enter<E: DeError>(self) -> Result<Self, E> {
        if self.depth >= self.max_depth {
            return Err(E::custom(format_args!(
                "JSON nesting depth exceeds maximum of {}",
                self.max_depth
            )));
        }
        Ok(Self {
            depth: self.depth + 1,
            ..self
        })
    }
}

impl<'de> DeserializeSeed<'de> for JsonDataVisitor<'_> {
    type Value = JsonData;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JsonDataVisitor<'_> {
    type Value = JsonData;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a valid JSON value")
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(JsonData::Null)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(JsonData::Null)
    }

    /// Forwards `self` unchanged, so `Option` wrapping does not consume a
    /// depth level — correctly so, since `Some(x)` is not itself a container.
    /// This does mean depth tracking does not cover *every* recursive call
    /// into `deserialize_any`; it is safe only because none of `serde_json`,
    /// `rmp-serde`, or common CBOR deserializers ever call `visit_some` from
    /// `deserialize_any` (self-describing formats decode `Option` via
    /// `visit_none`/direct value visits, not a wrapping `visit_some`).
    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(JsonData::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(JsonData::Integer(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(JsonData::from(v))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E>
    where
        E: DeError,
    {
        FiniteF64::try_from(v)
            .map(JsonData::Float)
            .map_err(E::custom)
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
    where
        E: DeError,
    {
        self.budget.charge(allocation_size(v.len()))?;
        Ok(JsonData::String(v.to_owned()))
    }

    fn visit_string<E>(self, mut v: String) -> Result<Self::Value, E>
    where
        E: DeError,
    {
        v.shrink_to_fit();
        self.budget.charge(allocation_size(v.capacity()))?;
        Ok(JsonData::String(v))
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let nested = self.enter()?;
        // The length hint is ignored: formats differ in giving one, and the
        // charge must not.
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(nested)? {
            if items.len() == items.capacity() {
                // Grown here, not by `push`, so that it is charged first.
                let grown = array_capacity(items.len() + 1);
                self.budget.charge_array(items.capacity(), grown)?;
                items.reserve_exact(grown - items.len());
            }
            items.push(item);
        }
        Ok(JsonData::Array(items))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let nested = self.enter()?;
        let expected = cautious_capacity::<(String, JsonData)>(map.size_hint());
        self.budget.charge_object(0, expected)?;
        let mut entries = HashMap::with_capacity(expected);
        // next_entry() cannot carry a seed for the value, so key and value are
        // read separately. Keys are String, not JsonData, so they do not recurse.
        while let Some(mut key) = map.next_key::<String>()? {
            key.shrink_to_fit();
            self.budget.charge(allocation_size(key.capacity()))?;
            let value = map.next_value_seed(nested)?;
            if entries.len() == entries.capacity() {
                // Grown here, not by `insert`, so that it is charged first; one
                // entry past the capacity takes the next table size.
                let capacity = entries.capacity();
                self.budget.charge_object(capacity, capacity + 1)?;
                entries.reserve(1);
            }
            entries.insert(key, value);
        }
        Ok(JsonData::Object(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fin(value: f64) -> FiniteF64 {
        FiniteF64::try_from(value).unwrap()
    }

    #[test]
    fn test_json_data_creation() {
        assert_eq!(JsonData::null(), JsonData::Null);
        assert_eq!(JsonData::bool(true), JsonData::Bool(true));
        assert_eq!(JsonData::float(42.0).unwrap(), JsonData::Float(fin(42.0)));
        assert_eq!(
            JsonData::string("hello"),
            JsonData::String("hello".to_string())
        );
    }

    #[test]
    fn test_json_data_type_checks() {
        assert!(JsonData::null().is_null());
        assert!(JsonData::bool(true).is_bool());
        assert!(JsonData::float(42.0).unwrap().is_number());
        assert!(JsonData::string("hello").is_string());
        assert!(JsonData::array(vec![]).is_array());
        assert!(JsonData::object(HashMap::new()).is_object());
    }

    #[test]
    fn test_json_data_conversions() {
        assert_eq!(JsonData::bool(true).as_bool(), Some(true));
        assert_eq!(JsonData::float(42.0).unwrap().as_f64(), Some(42.0));
        assert_eq!(JsonData::integer(42).as_i64(), Some(42));
        assert_eq!(JsonData::string("hello").as_str(), Some("hello"));
    }

    #[test]
    fn test_path_operations() {
        let mut data = JsonData::object(HashMap::new());

        // Set nested path
        assert!(data.set_path("user.name", JsonData::string("John")));
        assert!(data.set_path("user.age", JsonData::integer(30)));

        // Get nested path
        assert_eq!(data.path("user.name").unwrap().as_str(), Some("John"));
        assert_eq!(data.path("user.age").unwrap().as_i64(), Some(30));

        // Non-existent path
        assert!(data.path("user.email").is_none());
    }

    #[test]
    fn test_memory_size() {
        let data = JsonData::object(
            [
                ("name".to_string(), JsonData::string("John")),
                ("age".to_string(), JsonData::integer(30)),
            ]
            .into_iter()
            .collect(),
        );

        assert!(data.memory_size() > 0);
    }

    #[test]
    fn test_display() {
        let data = JsonData::object(
            [
                ("name".to_string(), JsonData::string("John")),
                ("active".to_string(), JsonData::bool(true)),
            ]
            .into_iter()
            .collect(),
        );

        let display = format!("{data}");
        assert!(display.contains("name"));
        assert!(display.contains("John"));
    }

    fn hash_of(value: &JsonData) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn test_signed_zero_equal_and_hash_equal() {
        let (pos, neg) = (JsonData::Float(fin(0.0)), JsonData::Float(fin(-0.0)));
        assert_eq!(pos, neg);
        assert_eq!(hash_of(&pos), hash_of(&neg));
        let set: std::collections::HashSet<JsonData> = [pos, neg].into_iter().collect();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn test_nested_float_equality_consistent_with_hash() {
        let a = JsonData::array(vec![JsonData::Float(fin(0.0)), JsonData::Float(fin(1.5))]);
        let b = JsonData::array(vec![JsonData::Float(fin(-0.0)), JsonData::Float(fin(1.5))]);
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));

        let entries = |zero: f64, order: [&str; 2]| {
            JsonData::object(
                order
                    .iter()
                    .map(|k| {
                        let v = if *k == "z" { zero } else { 2.5 };
                        (k.to_string(), JsonData::Float(fin(v)))
                    })
                    .collect(),
            )
        };
        let (x, y) = (entries(0.0, ["z", "n"]), entries(-0.0, ["n", "z"]));
        assert_eq!(x, y);
        assert_eq!(hash_of(&x), hash_of(&y));
        let nested = |o: JsonData| JsonData::object(HashMap::from([("o".to_string(), o)]));
        assert_eq!(hash_of(&nested(x)), hash_of(&nested(y)));
    }

    #[test]
    fn test_finite_f64_rejects_non_finite() {
        for value in [f64::NAN, -f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(FiniteF64::try_from(value), Err(NonFiniteFloat));
            assert!(matches!(
                JsonData::float(value),
                Err(DomainError::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn test_finite_f64_keeps_bits_and_folds_signed_zero() {
        let negative_zero = fin(-0.0);
        assert_eq!(negative_zero.get().to_bits(), (-0.0_f64).to_bits());
        assert_eq!(negative_zero, FiniteF64::ZERO);
        assert_eq!(
            hash_of(&JsonData::Float(negative_zero)),
            hash_of(&JsonData::Float(FiniteF64::ZERO))
        );
        assert_ne!(fin(1.0), fin(-1.0));
    }

    const DISPLAY_SAMPLES: [f64; 10] = [
        0.0,
        -0.0,
        1.0,
        0.1,
        1e300,
        1e-7,
        f64::MAX,
        f64::MIN_POSITIVE,
        5e-324,
        985.690_694_632_869_5,
    ];

    fn assert_display_contract(value: f64) {
        let text = fin(value).to_string();
        assert_eq!(text, serde_json::to_string(&value).unwrap());
        assert_eq!(text.parse::<f64>().unwrap().to_bits(), value.to_bits());
        let reparsed: JsonData = serde_json::from_str(&text).unwrap();
        assert!(reparsed.is_float(), "{text} reparsed as {reparsed:?}");
        assert_eq!(JsonData::Float(fin(value)).to_string(), text);
    }

    #[test]
    fn test_finite_f64_display_matches_serialize_and_round_trips_kind() {
        for value in DISPLAY_SAMPLES {
            assert_display_contract(value);
        }
    }

    proptest::proptest! {
        #[test]
        fn prop_finite_f64_display_contract(bits in proptest::num::u64::ANY) {
            let value = f64::from_bits(bits);
            proptest::prop_assume!(value.is_finite());
            assert_display_contract(value);
        }
    }

    #[test]
    fn test_display_is_valid_json_with_escapes() {
        let tricky = "q\" b\\ nl\n tab\t ctl\u{1} \u{7f} é";
        let data = JsonData::object(HashMap::from([
            (tricky.to_string(), JsonData::string(tricky)),
            (
                "list".to_string(),
                JsonData::array(vec![JsonData::string(tricky), JsonData::integer(1)]),
            ),
        ]));
        let parsed: serde_json::Value = serde_json::from_str(&data.to_string()).unwrap();
        assert_eq!(parsed, serde_json::to_value(&data).unwrap());
        assert_eq!(
            parsed[tricky],
            serde_json::Value::String(tricky.to_string())
        );

        let inner = JsonData::object(HashMap::from([(tricky.to_string(), JsonData::integer(1))]));
        let nested = JsonData::object(HashMap::from([
            ("a\"b".to_string(), inner.clone()),
            ("arr".to_string(), JsonData::array(vec![inner])),
        ]));
        let parsed: serde_json::Value = serde_json::from_str(&nested.to_string()).unwrap();
        assert_eq!(parsed, serde_json::to_value(&nested).unwrap());
    }

    #[test]
    fn test_deserialize_rejects_nan_float() {
        use serde::de::IntoDeserializer;
        let deserializer: serde::de::value::F64Deserializer<serde::de::value::Error> =
            f64::NAN.into_deserializer();
        let result: Result<JsonData, _> = JsonData::deserialize(deserializer);
        assert!(result.is_err());
    }

    #[test]
    fn test_deserialize_rejects_infinite_float() {
        use serde::de::IntoDeserializer;
        let deserializer: serde::de::value::F64Deserializer<serde::de::value::Error> =
            f64::INFINITY.into_deserializer();
        let result: Result<JsonData, _> = JsonData::deserialize(deserializer);
        assert!(result.is_err());
    }

    #[test]
    fn test_deserialize_malformed_json_errors() {
        let result: Result<JsonData, _> = serde_json::from_str("{not valid json");
        assert!(result.is_err());
    }

    #[test]
    fn test_large_u64_round_trips_exactly() {
        for value in [i64::MAX as u64 + 1, u64::MAX] {
            let text = value.to_string();
            let direct: JsonData = serde_json::from_str(&text).unwrap();
            let via_value =
                JsonData::from(serde_json::from_str::<serde_json::Value>(&text).unwrap());
            assert_eq!(serde_json::to_string(&direct).unwrap(), text);
            assert_eq!(serde_json::to_string(&via_value).unwrap(), text);
        }
    }

    #[test]
    fn test_deserialize_unicode_string_roundtrip() {
        let original = JsonData::string("Hello, 世界 🦀");
        let json = serde_json::to_string(&original).unwrap();
        let back: JsonData = serde_json::from_str(&json).unwrap();
        assert_eq!(original, back);
    }

    #[test]
    fn test_deserialize_deeply_nested_roundtrip() {
        let mut data = JsonData::string("leaf");
        for _ in 0..64 {
            data = JsonData::array(vec![data]);
        }
        let json = serde_json::to_string(&data).unwrap();
        let back: JsonData = serde_json::from_str(&json).unwrap();
        assert_eq!(data, back);
    }

    #[test]
    fn test_cautious_capacity_bounds_hostile_size_hint() {
        // A malicious length-prefixed payload can claim any hint up to
        // usize::MAX; the capped capacity must stay far below that,
        // regardless of what the untrusted hint claims.
        let capped = cautious_capacity::<JsonData>(Some(usize::MAX));
        assert!(capped * size_of::<JsonData>() <= MAX_PREALLOC_BYTES);

        let capped_pair = cautious_capacity::<(String, JsonData)>(Some(usize::MAX));
        assert!(capped_pair * size_of::<(String, JsonData)>() <= MAX_PREALLOC_BYTES);

        // A small, honest hint is never inflated beyond what was asked for.
        assert_eq!(cautious_capacity::<JsonData>(Some(3)), 3);
        assert_eq!(cautious_capacity::<JsonData>(None), 0);
    }

    #[test]
    fn test_cautious_capacity_bounds_mid_range_hostile_size_hint() {
        // usize::MAX overflows `capacity * size_of::<Element>()` and would
        // panic with "capacity overflow" even without a cap, which doesn't
        // exercise the actually-dangerous band: a hint large enough to
        // succeed uncapped (100_000_000 elements * 56 bytes ~= 5.6 GB for
        // `JsonData`) but far more than any legitimate payload needs.
        let hint = 100_000_000;
        let capped = cautious_capacity::<JsonData>(Some(hint));
        assert!(capped < hint);
        assert!(capped * size_of::<JsonData>() <= MAX_PREALLOC_BYTES);
    }

    /// Minimal hand-rolled `SeqAccess` that reports a hostile `size_hint()`
    /// (`usize::MAX`) while only ever yielding `remaining` real elements —
    /// simulates a length-prefixed format (MessagePack/CBOR) lying about
    /// how many elements follow.
    struct HostileSeqAccess {
        remaining: usize,
    }

    impl<'de> SeqAccess<'de> for HostileSeqAccess {
        type Error = serde_json::Error;

        fn next_element_seed<T>(&mut self, seed: T) -> Result<Option<T::Value>, Self::Error>
        where
            T: serde::de::DeserializeSeed<'de>,
        {
            if self.remaining == 0 {
                return Ok(None);
            }
            self.remaining -= 1;
            seed.deserialize(serde_json::Value::Null).map(Some)
        }

        fn size_hint(&self) -> Option<usize> {
            Some(usize::MAX)
        }
    }

    struct HostileSeqDeserializer;

    impl<'de> Deserializer<'de> for HostileSeqDeserializer {
        type Error = serde_json::Error;

        fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
        where
            V: Visitor<'de>,
        {
            visitor.visit_seq(HostileSeqAccess { remaining: 3 })
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    #[test]
    fn test_visit_seq_ignores_hostile_size_hint() {
        // If size_hint() were trusted directly, `Vec::with_capacity` would
        // panic with "capacity overflow" (usize::MAX * size_of::<JsonData>()
        // overflows) before reaching this assertion; see
        // test_cautious_capacity_bounds_mid_range_hostile_size_hint for a
        // hint that stays within range and would actually allocate.
        let result: JsonData = JsonData::deserialize(HostileSeqDeserializer).unwrap();
        assert_eq!(
            result,
            JsonData::Array(vec![JsonData::Null, JsonData::Null, JsonData::Null])
        );
    }

    /// Minimal hand-rolled `MapAccess` counterpart to [`HostileSeqAccess`].
    struct HostileMapAccess {
        remaining: usize,
    }

    impl<'de> MapAccess<'de> for HostileMapAccess {
        type Error = serde_json::Error;

        fn next_key_seed<K>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error>
        where
            K: serde::de::DeserializeSeed<'de>,
        {
            if self.remaining == 0 {
                return Ok(None);
            }
            self.remaining -= 1;
            seed.deserialize(serde_json::Value::String(format!("k{}", self.remaining)))
                .map(Some)
        }

        fn next_value_seed<V>(&mut self, seed: V) -> Result<V::Value, Self::Error>
        where
            V: serde::de::DeserializeSeed<'de>,
        {
            seed.deserialize(serde_json::Value::Null)
        }

        fn size_hint(&self) -> Option<usize> {
            Some(usize::MAX)
        }
    }

    struct HostileMapDeserializer;

    impl<'de> Deserializer<'de> for HostileMapDeserializer {
        type Error = serde_json::Error;

        fn deserialize_any<V>(self, visitor: V) -> Result<V::Value, Self::Error>
        where
            V: Visitor<'de>,
        {
            visitor.visit_map(HostileMapAccess { remaining: 2 })
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    #[test]
    fn test_visit_map_ignores_hostile_size_hint() {
        let result: JsonData = JsonData::deserialize(HostileMapDeserializer).unwrap();
        assert!(result.is_object());
        assert_eq!(result.as_object().unwrap().len(), 2);
    }

    #[test]
    fn test_serde_json_to_value_roundtrip_primitives() {
        let data = JsonData::string("hello");
        let value = serde_json::to_value(&data).unwrap();
        let back = JsonData::from(value);
        assert_eq!(data, back);
    }

    #[test]
    fn test_serde_json_to_value_roundtrip_complex() {
        let data = JsonData::object(
            [
                ("name".to_string(), JsonData::string("John")),
                ("age".to_string(), JsonData::integer(30)),
                ("active".to_string(), JsonData::bool(true)),
            ]
            .into_iter()
            .collect(),
        );

        let value = serde_json::to_value(&data).unwrap();
        let back = JsonData::from(value);
        assert_eq!(data, back);
    }

    /// `levels` nested MessagePack fixarray-of-1 headers wrapping a nil.
    fn nested_msgpack(levels: usize) -> Vec<u8> {
        let mut buf = vec![0x91u8; levels];
        buf.push(0xc0);
        buf
    }

    #[test]
    fn test_deserialize_msgpack_at_max_depth_succeeds() {
        let data: Result<JsonData, _> =
            rmp_serde::from_slice(&nested_msgpack(MAX_DESERIALIZE_DEPTH));
        assert!(data.is_ok(), "{:?}", data.err());
    }

    #[test]
    fn test_deserialize_msgpack_beyond_max_depth_rejected() {
        let err = rmp_serde::from_slice::<JsonData>(&nested_msgpack(MAX_DESERIALIZE_DEPTH + 1))
            .unwrap_err()
            .to_string();
        // Assert on our message, not just is_err(), so the test cannot pass
        // because rmp-serde rejected the input for an unrelated reason.
        assert!(err.contains("nesting depth"), "{err}");
    }

    #[test]
    fn test_deserialize_json_beyond_max_depth_rejected() {
        let levels = MAX_DESERIALIZE_DEPTH + 1;
        let json = format!("{}1{}", "[".repeat(levels), "]".repeat(levels));
        let err = serde_json::from_str::<JsonData>(&json)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nesting depth"), "{err}");
    }

    /// Without the depth guard this aborts the test process with a stack
    /// overflow (verified). nextest runs each test in its own process, so the
    /// abort is reported as a failure rather than taking down the suite.
    ///
    /// 2 MiB gives real margin over the 64 levels of rmp-serde + visitor
    /// frames the guard actually needs (a 512 KiB stack was observed to work
    /// on macOS/arm64 debug builds, but with well under 2x headroom over the
    /// point it started overflowing — too tight to trust across a 3-OS CI
    /// matrix, where MSVC debug frames in particular run larger). 2 MiB is
    /// still far below the ~8 MiB platform default, so a regression that
    /// removed the guard and let this 100 000-level payload recurse
    /// unbounded would still overflow and fail the test.
    #[test]
    fn test_deserialize_extreme_nesting_does_not_overflow_stack() {
        let payload = nested_msgpack(100_000);
        let err = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                rmp_serde::from_slice::<JsonData>(&payload)
                    .unwrap_err()
                    .to_string()
            })
            .expect("thread spawn")
            .join()
            .expect("worker must return an error, not overflow the stack");
        assert!(err.contains("nesting depth"), "{err}");
    }

    /// Nested array32 headers each claiming ~16.7M elements: the depth guard,
    /// not the per-collection cap, is what stops this.
    #[test]
    fn test_deserialize_nested_large_size_hints_rejected_at_depth() {
        let mut buf = Vec::new();
        for _ in 0..200 {
            buf.extend_from_slice(&[0xdd, 0x00, 0xff, 0xff, 0xff]);
        }
        let err = rmp_serde::from_slice::<JsonData>(&buf)
            .unwrap_err()
            .to_string();
        assert!(err.contains("nesting depth"), "{err}");
    }

    fn heap_sizes(data: &JsonData) -> HeapSizes {
        data.heap_sizes_within(usize::MAX).unwrap()
    }

    /// Deserializes within `limit` bytes and returns what was charged.
    fn decode_within<'de, D: Deserializer<'de>>(
        limit: usize,
        deserializer: D,
    ) -> (Result<JsonData, D::Error>, usize) {
        let budget = DecodeBudget::new(limit);
        let data = JsonDataVisitor {
            depth: 0,
            max_depth: MAX_DESERIALIZE_DEPTH,
            budget: &budget,
        }
        .deserialize(deserializer);
        (data, limit - budget.left.get())
    }

    /// The charge is what the source predicts and what the result takes, the
    /// same through JSON, through MessagePack and its length hints, and through
    /// a `serde_json::Value`; one byte less is refused.
    fn assert_charged_as_predicted(source: &JsonData) {
        let text = serde_json::to_string(source).unwrap();
        let packed = rmp_serde::to_vec(source).unwrap();
        let tree = serde_json::to_value(source).unwrap();
        let expected = heap_sizes(source).deserialized;
        let json = |limit| decode_within(limit, &mut serde_json::Deserializer::from_str(&text));
        let msgpack = |limit| decode_within(limit, &mut rmp_serde::Deserializer::new(&packed[..]));
        let value = |limit| decode_within(limit, tree.clone());

        for (data, charged) in [
            (json(usize::MAX).0, json(expected).1),
            (
                msgpack(usize::MAX).0.map_err(DeError::custom),
                msgpack(expected).1,
            ),
            (value(usize::MAX).0, value(expected).1),
        ] {
            assert_eq!(heap_sizes(&data.unwrap()).held, expected);
            assert_eq!(charged, expected);
        }

        if expected > 0 {
            let error = json(expected - 1).0.unwrap_err().to_string();
            assert!(error.contains("bytes of memory"), "{error}");
            assert!(msgpack(expected - 1).0.is_err());
            assert!(value(expected - 1).0.is_err());
        }
    }

    #[test]
    fn test_deserialize_charge_matches_memory_across_growth() {
        // The last length is above the preallocation cap of objects, so a
        // hinted one also grows.
        for length in [0, 1, 3, 4, 5, 7, 8, 14, 15, 28, 29, 57, 1_000, 20_000] {
            assert_charged_as_predicted(&JsonData::array(vec![JsonData::Null; length]));
            assert_charged_as_predicted(&JsonData::object(
                (0..length)
                    .map(|i| (i.to_string(), JsonData::string("text")))
                    .collect(),
            ));
        }
    }

    #[test]
    fn test_deserialize_charge_ignores_spare_capacity_of_the_source() {
        let mut text = String::with_capacity(1_000);
        text.push_str("text");
        let mut items = Vec::with_capacity(100);
        items.push(JsonData::String(text));
        let mut entries = HashMap::with_capacity(100);
        entries.insert("key".to_string(), JsonData::Array(items));

        assert_charged_as_predicted(&JsonData::Object(entries));
    }

    fn arbitrary_data() -> impl proptest::strategy::Strategy<Value = JsonData> {
        use proptest::prelude::*;

        let leaf = prop_oneof![
            Just(JsonData::Null),
            any::<i64>().prop_map(JsonData::integer),
            ".{0,40}".prop_map(JsonData::string),
        ];
        leaf.prop_recursive(6, 400, 40, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..40).prop_map(JsonData::array),
                prop::collection::hash_map(".{0,6}", inner, 0..40).prop_map(JsonData::object),
            ]
        })
    }

    proptest::proptest! {
        #[test]
        fn prop_deserialize_charge_matches_memory(source in arbitrary_data()) {
            assert_charged_as_predicted(&source);
        }
    }

    #[test]
    fn test_deserialize_charges_repeated_keys_every_time() {
        let text = r#"{"a":"first value","a":"other value"}"#;
        let (data, charged) =
            decode_within(usize::MAX, &mut serde_json::Deserializer::from_str(text));
        assert!(charged > heap_sizes(&data.unwrap()).held);
    }

    /// About 1.2 MiB of text that decodes to more than [`MAX_DESERIALIZE_BYTES`].
    #[test]
    fn test_deserialize_rejects_value_above_memory_limit() {
        let chain = format!("{}1{}", "[".repeat(60), "]".repeat(60));
        let text = format!("[{}]", vec![chain; 10_000].join(","));
        let error = serde_json::from_str::<JsonData>(&text)
            .unwrap_err()
            .to_string();
        assert!(error.contains("bytes of memory"), "{error}");
    }
}
