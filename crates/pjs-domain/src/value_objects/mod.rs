//! Domain Value Objects
//!
//! Immutable objects that represent concepts in the domain
//! with no conceptual identity, only defined by their attributes.

mod backpressure;
mod depth_guard;
mod id;
mod json_data;
mod json_path;
mod priority;
mod schema;
mod trained_dictionary;

pub use backpressure::BackpressureSignal;
pub use depth_guard::{DepthGuard, enter_deserialize_depth};
pub use id::{Id, IdMarker, SessionId, SessionMarker, StreamId, StreamMarker};
pub use json_data::{
    FiniteF64, JsonData, LargeUnsigned, MAX_DESERIALIZE_BYTES, MAX_DESERIALIZE_DEPTH,
    NonFiniteFloat,
};
pub(crate) use json_data::{HeapSizes, allocation_size, table_size};
pub(crate) use json_path::encoded_key_segment_len;
pub use json_path::{JsonPath, PathSegment};
pub use priority::Priority;
pub use schema::{Schema, SchemaId, SchemaType, SchemaValidationError, SchemaValidationResult};
pub use trained_dictionary::{MAX_TRAINED_DICTIONARY_BYTES, TrainedDictionary};
