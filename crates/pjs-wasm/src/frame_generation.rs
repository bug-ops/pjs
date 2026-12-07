//! Shared frame-generation algorithm for the WASM bindings.
//!
//! `PjsParser::generate_frames_internal` and `PriorityStream::generate_frames_internal`
//! both plan the delivery with [`pjson_rs_domain::services::plan_patches`], the
//! planner behind HTTP generation, then emit one patch frame per priority level
//! followed by a completion frame. This module is the single implementation both
//! structs wrap.

use crate::priority_assignment::PriorityAssigner;
use pjson_rs_domain::entities::Frame;
use pjson_rs_domain::services::plan_patches;
use pjson_rs_domain::value_objects::{JsonData, Priority, StreamId};

/// The frame's wire payload as `JsonData`, for assertions on its structure.
#[cfg(test)]
pub(crate) fn payload_data(frame: &Frame) -> JsonData {
    JsonData::from(serde_json::to_value(frame.body()).expect("body serializes"))
}

/// Generate priority-ordered frames for `data`: a skeleton frame, one patch frame per
/// priority level at or above `min_priority`, then a completion frame.
///
/// Each value is delivered once, and a value below `min_priority` is absent from
/// the skeleton too. A non-object root (array or scalar) is one root `set` patch,
/// subject to the threshold like any other value.
pub(crate) fn generate_frames(
    priority_assigner: &PriorityAssigner,
    data: &JsonData,
    stream_id: StreamId,
    min_priority: Priority,
    max_depth: usize,
) -> Result<Vec<Frame>, String> {
    let plan = plan_patches(data, min_priority, priority_assigner.heuristic(), max_depth);
    let mut frames = vec![Frame::skeleton(stream_id, 0, plan.skeleton)];
    let mut sequence = 1u64;

    let mut patches = plan.patches.into_iter().peekable();
    while let Some((first, priority)) = patches.next() {
        let mut level = vec![first];
        while let Some((patch, _)) = patches.next_if(|(_, next)| *next == priority) {
            level.push(patch);
        }
        let frame = Frame::patch(stream_id, sequence, priority, level)
            .map_err(|e| format!("Failed to create patch frame: {:?}", e))?;
        frames.push(frame);
        sequence += 1;
    }

    frames.push(Frame::complete(stream_id, sequence, None));

    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PjsParser, PriorityStream};
    use std::collections::HashMap;

    /// Regression test for #433: `PjsParser` and `PriorityStream` must emit
    /// identical frames for identical input now that both delegate to this
    /// module instead of maintaining separate copies of the algorithm.
    #[test]
    fn parser_and_stream_emit_identical_frames() {
        let mut obj = HashMap::new();
        obj.insert("id".to_string(), JsonData::Integer(1));
        obj.insert("name".to_string(), JsonData::String("Alice".to_string()));
        obj.insert("bio".to_string(), JsonData::String("Developer".to_string()));
        obj.insert("logs".to_string(), JsonData::Array(vec![]));
        let data = JsonData::Object(obj);

        let stream_id = StreamId::new();
        let min_priority = Priority::LOW;

        let parser_frames = PjsParser::new()
            .generate_frames_internal(&data, stream_id, min_priority)
            .expect("PjsParser frame generation failed");
        let stream_frames = PriorityStream::new()
            .generate_frames_internal(&data, stream_id, min_priority)
            .expect("PriorityStream frame generation failed");

        assert_eq!(
            parser_frames.len(),
            stream_frames.len(),
            "PjsParser and PriorityStream must emit the same number of frames for identical input"
        );
        for (parser_frame, stream_frame) in parser_frames.iter().zip(stream_frames.iter()) {
            assert_eq!(parser_frame.frame_type(), stream_frame.frame_type());
            assert_eq!(parser_frame.sequence(), stream_frame.sequence());
            assert_eq!(parser_frame.priority(), stream_frame.priority());
            assert_eq!(parser_frame.body(), stream_frame.body());
        }
    }
}
