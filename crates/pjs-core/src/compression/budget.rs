//! Byte budget of one decompression call, shared by the decoder that enforces it and the encoder
//! that must not emit anything it would refuse.
//!
//! The estimate uses fixed node sizes, not `size_of`: encoder and decoder are usually different
//! builds, and `Value` differs between targets and `serde_json` features.

use crate::domain::{DomainError, DomainResult};
use serde_json::Value as JsonValue;

/// Byte limit on the estimated expanded output of one decompression call (10 MB).
///
/// A build with larger nodes than the fixed ones (`serde_json/preserve_order`: 72-byte `Value`)
/// allocates up to about 2.25 times this, which is still a constant bound.
pub(crate) const MAX_DECOMPRESSED_SIZE: usize = 10_485_760;

const VALUE_NODE_BYTES: usize = 32;
/// Estimated heap size of one BTreeMap leaf node.
pub(crate) const OBJECT_NODE_BYTES: usize = 640;
const OBJECT_ENTRY_BYTES: usize = 24;

/// Conservative estimate of the heap memory one clone of `value` occupies
pub(crate) fn heap_estimate(value: &JsonValue) -> usize {
    let own = match value {
        JsonValue::String(s) => s.len(),
        JsonValue::Array(arr) => arr.iter().map(heap_estimate).fold(0, usize::saturating_add),
        JsonValue::Object(obj) if obj.is_empty() => 0,
        JsonValue::Object(obj) => obj
            .iter()
            .map(|(key, child)| {
                key.len()
                    .saturating_add(OBJECT_ENTRY_BYTES)
                    .saturating_add(heap_estimate(child))
            })
            .fold(OBJECT_NODE_BYTES, usize::saturating_add),
        _ => 0,
    };
    own.saturating_add(VALUE_NODE_BYTES)
}

/// [`heap_estimate`] of the string value `s`, without building it.
pub(crate) fn string_heap_estimate(s: &str) -> usize {
    s.len().saturating_add(VALUE_NODE_BYTES)
}

/// Remaining allowance, in estimated heap bytes, for expanded output of one decompression call
#[derive(Debug)]
pub(crate) struct ByteBudget {
    remaining: usize,
    limit: usize,
}

impl ByteBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            limit,
        }
    }

    /// Reserves `unit_bytes * count` bytes; `false`, leaving the budget unchanged, if they do
    /// not fit.
    pub(crate) fn try_reserve(&mut self, unit_bytes: usize, count: usize) -> bool {
        unit_bytes
            .checked_mul(count)
            .and_then(|total| self.remaining.checked_sub(total))
            .map(|left| self.remaining = left)
            .is_some()
    }

    /// [`Self::try_reserve`] for the decoder, failing before any allocation happens.
    pub(crate) fn charge(&mut self, unit_bytes: usize, count: usize) -> DomainResult<()> {
        self.try_reserve(unit_bytes, count)
            .then_some(())
            .ok_or_else(|| {
                DomainError::CompressionError(format!(
                    "Decompressed size exceeds maximum {}",
                    self.limit
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Run with `--features serde_json/preserve_order`, which changes the size of `Value`, to
    /// check that the estimate does not follow it.
    #[test]
    fn estimate_does_not_depend_on_the_build() {
        assert_eq!(heap_estimate(&json!(null)), 32);
        assert_eq!(string_heap_estimate("abc"), 35);
        assert_eq!(
            heap_estimate(&json!({"ab": [1]})),
            32 + 640 + 2 + 24 + (32 + 32)
        );
    }
}
