//! The source document of a stream together with the memory it is charged for.

use crate::{
    DomainError, DomainResult,
    entities::{Frame, stream::STREAM_OVERHEAD_BYTES},
    services::patch_plan::{PatchCost, planned_patch_cost},
    value_objects::{HeapSizes, JsonData, MAX_DESERIALIZE_DEPTH, allocation_size, table_size},
};
use std::sync::Arc;

/// Most patch frames of one delivery that [`SourceDocument::retained_bytes`]
/// accounts for. A host that stores frames must not request more.
pub const MAX_CHARGED_PATCH_FRAMES: usize = 1_000;

/// The data of a stream, shared between clones, with an upper estimate of the
/// memory it takes to hold it and to hold the frames built from it.
///
/// Building one traverses the whole document once, so a repository can do it
/// before taking a lock and refuse a document before any frame is planned.
/// Clones share the data.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::entities::SourceDocument;
/// use pjson_rs_domain::entities::stream::STREAM_OVERHEAD_BYTES;
/// use pjson_rs_domain::value_objects::JsonData;
///
/// let document = SourceDocument::from(JsonData::from(serde_json::json!([1, 2, 3])));
///
/// assert!(document.retained_bytes() > STREAM_OVERHEAD_BYTES + 3 * size_of::<JsonData>());
/// ```
#[derive(Debug, Clone)]
pub struct SourceDocument {
    data: Arc<JsonData>,
    /// Upper estimate of the heap below the data; `None` for data nested deeper
    /// than [`MAX_DESERIALIZE_DEPTH`], which the measuring walk does not enter.
    heap: Option<HeapSizes>,
    /// Upper estimate of the stored frames of one delivery: the skeleton, every
    /// value once, the patches with their full paths and the frames around them.
    frame_bytes: usize,
    /// [`PatchCost::encoded`] of the data.
    encoded_patch_overhead: usize,
}

impl SourceDocument {
    /// Upper estimate of the memory an unfinished stream of this document
    /// retains: the figure [`Stream::retained_bytes`] starts with. It is
    /// `usize::MAX` for a document that [`Self::check_depth`] refuses.
    ///
    /// [`Stream::retained_bytes`]: crate::entities::Stream::retained_bytes
    pub fn retained_bytes(&self) -> usize {
        STREAM_OVERHEAD_BYTES
            .saturating_add(self.source_bytes().unwrap_or(usize::MAX))
            .saturating_add(self.frame_bytes)
    }

    /// Refuses a document whose serialized form could not be read back:
    /// decoding stops at [`MAX_DESERIALIZE_DEPTH`] nested arrays and objects,
    /// while data built in code has no such bound. An aggregate checks this
    /// before it admits the document.
    ///
    /// The answer is recorded when the document is built, so asking costs
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidInput`] for a document nested deeper than
    /// the limit.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs_domain::MAX_DESERIALIZE_DEPTH;
    /// use pjson_rs_domain::entities::SourceDocument;
    /// use pjson_rs_domain::value_objects::JsonData;
    ///
    /// let nested = |levels| {
    ///     (0..levels).fold(JsonData::Null, |inner, _| JsonData::array(vec![inner]))
    /// };
    ///
    /// assert!(SourceDocument::from(nested(MAX_DESERIALIZE_DEPTH)).check_depth().is_ok());
    /// assert!(SourceDocument::from(nested(MAX_DESERIALIZE_DEPTH + 1)).check_depth().is_err());
    /// ```
    pub fn check_depth(&self) -> DomainResult<()> {
        if self.heap.is_some() {
            Ok(())
        } else {
            Err(DomainError::InvalidInput(format!(
                "Document nesting depth exceeds maximum of {MAX_DESERIALIZE_DEPTH}"
            )))
        }
    }

    /// Heap bytes deserializing the data is charged, which depends on its
    /// content alone. Above
    /// [`MAX_DESERIALIZE_BYTES`](crate::MAX_DESERIALIZE_BYTES) a stored copy of
    /// the document could not be read back, so a host refuses it on admission.
    /// It is `usize::MAX` for a document that [`Self::check_depth`] refuses.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs_domain::MAX_DESERIALIZE_BYTES;
    /// use pjson_rs_domain::entities::SourceDocument;
    /// use pjson_rs_domain::value_objects::JsonData;
    ///
    /// let document = SourceDocument::from(JsonData::from(serde_json::json!([1, 2, 3])));
    ///
    /// assert!(document.deserialized_bytes() <= MAX_DESERIALIZE_BYTES);
    /// ```
    pub fn deserialized_bytes(&self) -> usize {
        self.heap.map_or(usize::MAX, |heap| heap.deserialized)
    }

    /// Upper estimate of the bytes the patches of one delivery take in JSON
    /// beside their values: the path of each, escaped as it is sent, and the
    /// object around it. Keys above many values are repeated in every patch, so
    /// this can be far larger than the document, and a host bounds it on
    /// admission.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs_domain::entities::SourceDocument;
    /// use pjson_rs_domain::value_objects::JsonData;
    ///
    /// let key = "k".repeat(1_000);
    /// let data = JsonData::from(serde_json::json!({ key: {"a": 1, "b": 2} }));
    ///
    /// assert!(SourceDocument::from(data).encoded_patch_overhead() > 2 * 1_000);
    /// ```
    pub fn encoded_patch_overhead(&self) -> usize {
        self.encoded_patch_overhead
    }

    /// Upper estimate of the memory the data occupies.
    fn source_bytes(&self) -> Option<usize> {
        self.heap.map(shared_data_bytes)
    }

    pub(crate) fn into_parts(self) -> (Arc<JsonData>, usize, usize) {
        let source_bytes = self.source_bytes().unwrap_or(usize::MAX);
        (self.data, source_bytes, self.frame_bytes)
    }
}

impl From<JsonData> for SourceDocument {
    fn from(data: JsonData) -> Self {
        let heap = data.heap_sizes_within(MAX_DESERIALIZE_DEPTH);
        let source_bytes = heap.map(shared_data_bytes);
        let PatchCost {
            held: patch_bytes,
            encoded: encoded_patch_overhead,
            patches: leaves,
        } = planned_patch_cost(&data, MAX_DESERIALIZE_DEPTH);
        let skeleton_bytes = size_of::<JsonData>() + skeleton_heap_bytes(&data, 0);
        // Patch frames plus skeleton and completion, doubled for the growth
        // slack of the queue that stores them.
        let frames = leaves.min(MAX_CHARGED_PATCH_FRAMES) + 2;
        let frame_bytes = source_bytes
            .unwrap_or(usize::MAX)
            .saturating_add(skeleton_bytes)
            .saturating_add(patch_bytes)
            .saturating_add(frames * 2 * size_of::<Frame>());
        Self {
            data: Arc::new(data),
            heap,
            frame_bytes,
            encoded_patch_overhead,
        }
    }
}

/// Memory of data whose heap is `heap`, held in an `Arc`: the value and the two
/// counters share one allocation.
fn shared_data_bytes(heap: HeapSizes) -> usize {
    size_of::<JsonData>()
        .saturating_add(heap.held)
        .saturating_add(2 * size_of::<usize>())
}

/// Heap of the skeleton of `data`, without building it: only objects and their
/// keys survive, array items and leaf text are not copied.
fn skeleton_heap_bytes(data: &JsonData, depth: usize) -> usize {
    match data {
        JsonData::Object(map) if depth < MAX_DESERIALIZE_DEPTH => map.iter().fold(
            allocation_size(table_size(map.capacity(), size_of::<(String, JsonData)>())),
            |total, (key, value)| {
                total
                    .saturating_add(allocation_size(key.len()))
                    .saturating_add(skeleton_heap_bytes(value, depth + 1))
            },
        ),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_empty_container_past_the_deepest_level_is_refused() {
        for empty in [JsonData::array(Vec::new()), JsonData::object([].into())] {
            let nested =
                |levels| (0..levels).fold(empty.clone(), |inner, _| JsonData::array(vec![inner]));

            let deepest = SourceDocument::from(nested(MAX_DESERIALIZE_DEPTH - 1));
            let too_deep = SourceDocument::from(nested(MAX_DESERIALIZE_DEPTH));

            assert!(deepest.check_depth().is_ok(), "{empty:?}");
            assert!(too_deep.check_depth().is_err(), "{empty:?}");
            assert_eq!(too_deep.retained_bytes(), usize::MAX);
        }
    }

    #[test]
    fn test_estimate_counts_every_element() {
        let elements = 10_000;
        let data = JsonData::array(vec![JsonData::integer(1); elements]);

        let document = SourceDocument::from(data);

        assert!(document.source_bytes().unwrap() >= elements * size_of::<JsonData>());
    }

    #[test]
    fn test_skeleton_charge_covers_the_built_skeleton() {
        let data = JsonData::from(serde_json::json!({
            "users": [{"name": "ada", "tags": ["a", "b"]}],
            "meta": {"page": {"next": null, "size": 10}, "title": "x".repeat(100), "empty": {}},
        }));

        let charged = size_of::<JsonData>() + skeleton_heap_bytes(&data, 0);
        let built = crate::services::skeleton(&data, MAX_DESERIALIZE_DEPTH).memory_size();

        assert!(charged >= built);
        assert!(charged < data.memory_size());
    }

    #[test]
    fn test_frame_estimate_counts_array_data_once() {
        let data = JsonData::array(vec![JsonData::integer(1); 10_000]);

        let document = SourceDocument::from(data);

        let source_bytes = document.source_bytes().unwrap();
        assert!(document.frame_bytes >= source_bytes);
        assert!(document.frame_bytes < source_bytes + (1 << 12));
    }

    #[test]
    fn test_frame_estimate_counts_the_keys_the_skeleton_keeps() {
        let key = "k".repeat(64 * 1024);
        let data = JsonData::object([(key.clone(), JsonData::integer(1))].into());

        let document = SourceDocument::from(data);

        // The source, the skeleton and the patch path each hold the key.
        assert!(document.frame_bytes >= 3 * key.len());
    }

    #[test]
    fn test_frame_estimate_counts_the_path_of_every_leaf() {
        let key = "k".repeat(64 * 1024);
        let leaves = (0..1_000)
            .map(|i| (i.to_string(), JsonData::integer(1)))
            .collect();
        let data = JsonData::object([(key.clone(), JsonData::object(leaves))].into());

        let document = SourceDocument::from(data);

        assert!(document.source_bytes().unwrap() < 1 << 20);
        assert!(document.frame_bytes >= 1_000 * key.len());
    }
}
