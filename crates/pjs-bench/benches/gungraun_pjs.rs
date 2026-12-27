//! Instruction-count benchmarks of PJS hot paths (ADR-002, #981): priority
//! analysis, patch planning and frame serialization.
//!
//! Valgrind runs on Linux only, so other targets compile an empty `main`.

#[cfg(target_os = "linux")]
#[path = "common/documents.rs"]
mod documents;

#[cfg(target_os = "linux")]
#[expect(clippy::expect_used, reason = "benchmark harness")]
mod linux {
    use gungraun::{library_benchmark, library_benchmark_group};
    use pjson_rs::PriorityStreamer;
    use pjson_rs_domain::entities::Frame;
    use pjson_rs_domain::services::{PatchPlan, PriorityHeuristicConfig, plan_patches};
    use pjson_rs_domain::value_objects::{JsonData, Priority, StreamId};
    use serde_json::{Value, json};
    use std::hint::black_box;

    use super::documents::{deep_document, wide_document};

    const WIDE_LEAVES: usize = 1_000;
    const DEEP_LEVELS: usize = 64;
    const MAX_DEPTH: usize = DEEP_LEVELS + 1;

    #[library_benchmark]
    #[bench::wide(wide_document(WIDE_LEAVES))]
    #[bench::deep(deep_document(DEEP_LEVELS))]
    fn priority_analyze(document: Value) -> Value {
        black_box(
            PriorityStreamer::new()
                .analyze(black_box(&document))
                .expect("analyze succeeds"),
        );
        document
    }

    #[library_benchmark]
    #[bench::wide(JsonData::from(wide_document(WIDE_LEAVES)))]
    #[bench::deep(JsonData::from(deep_document(DEEP_LEVELS)))]
    fn patch_planning(data: JsonData) -> (JsonData, PatchPlan) {
        let plan = plan_patches(
            black_box(&data),
            Priority::CRITICAL,
            &PriorityHeuristicConfig::default(),
            MAX_DEPTH,
        );
        (data, plan)
    }

    /// A patch frame with a fixed id and timestamp, whose encoding does not vary between runs.
    fn patch_frame(document: Value) -> Frame {
        let patches = plan_patches(
            &JsonData::from(document),
            Priority::BACKGROUND,
            &PriorityHeuristicConfig::default(),
            MAX_DEPTH,
        )
        .patches
        .into_iter()
        .map(|(patch, _)| patch)
        .collect();
        let frame = Frame::patch(StreamId::new(), 1, Priority::MEDIUM, patches)
            .expect("a non-empty patch frame");
        let mut wire = serde_json::to_value(&frame).expect("frame encodes");
        wire["stream_id"] = json!("00000000-0000-4000-8000-000000000001");
        wire["timestamp"] = json!("2026-01-01T00:00:00Z");
        serde_json::from_value(wire).expect("frame decodes")
    }

    #[library_benchmark]
    #[bench::wide(patch_frame(wide_document(WIDE_LEAVES)))]
    fn frame_encoding(frame: Frame) -> (Frame, Vec<u8>) {
        let bytes = serde_json::to_vec(black_box(&frame)).expect("frame encodes");
        (frame, bytes)
    }

    library_benchmark_group!(
        name = hot_paths,
        benchmarks = [priority_analyze, patch_planning, frame_encoding]
    );
}

#[cfg(target_os = "linux")]
use linux::hot_paths;

#[cfg(target_os = "linux")]
gungraun::main!(library_benchmark_groups = hot_paths);

#[cfg(not(target_os = "linux"))]
fn main() {}
