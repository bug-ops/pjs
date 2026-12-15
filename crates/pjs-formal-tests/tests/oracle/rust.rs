//! The Rust side of every operation, with the oracle's JSON input and output shapes.
//!
//! Inputs may carry an `"overrides"` object, which the oracle ignores: it receives the resulting
//! priority `"table"`, Rust rebuilds the same heuristic from the overrides.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Arc;

use jiff::Timestamp;
use pjs_formal_tests::{decode, encode, path_from_json, path_to_json};
use pjson_rs::error::PatchError;
use pjson_rs::stream::JsonReconstructor;
use pjson_rs::stream::patch::WirePatch;
use pjson_rs::stream::priority::{JsonPatch, PriorityStreamFrame};
use pjson_rs_domain::clock::TimeProvider;
use pjson_rs_domain::entities::Stream;
use pjson_rs_domain::entities::frame::{FrameBody, FramePatch};
use pjson_rs_domain::entities::stream::StreamConfig;
use pjson_rs_domain::services::{PatchPlan, PriorityHeuristicConfig, plan_patches, skeleton};
use pjson_rs_domain::value_objects::{JsonData, JsonPath, Priority, SessionId};
use serde_json::{Value, json};

use super::Op;

/// Decodes a tagged value.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn data(tagged: &Value) -> JsonData {
    decode(tagged).expect("input is a tagged value")
}

/// Decodes a tagged value into `serde_json` form.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn value(tagged: &Value) -> Value {
    serde_json::to_value(data(tagged)).expect("finite data converts to Value")
}

/// Encodes a domain value in the tagged form.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn tag_data(data: &JsonData) -> Value {
    encode(&serde_json::to_value(data).expect("finite data converts to Value"))
}

/// Decodes a segment array.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn path(json: &Value) -> JsonPath {
    path_from_json(json).expect("input is a segment array")
}

/// Reads an unsigned integer.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn number(json: &Value) -> usize {
    usize::try_from(json.as_u64().expect("input is an unsigned integer")).expect("64-bit host")
}

/// Reads the non-zero `max_frames` field of an oracle input.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn frame_budget(input: &Value) -> NonZeroUsize {
    NonZeroUsize::new(number(&input["max_frames"])).expect("max_frames is at least 1")
}

/// Reads a JSON array.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn items(json: &Value) -> &[Value] {
    json.as_array().expect("input is an array")
}

/// Reads a priority in `1..=255`.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn priority(json: &Value) -> Priority {
    let raw = u8::try_from(number(json)).expect("priority fits u8");
    Priority::new(raw).expect("priority is not zero")
}

/// The `"overrides"` object of an input, empty when absent.
pub fn overrides(input: &Value) -> HashMap<String, Priority> {
    input["overrides"]
        .as_object()
        .map(|rules| {
            rules
                .iter()
                .map(|(key, rank)| (key.clone(), priority(rank)))
                .collect()
        })
        .unwrap_or_default()
}

/// The default heuristic with the input's overrides.
pub fn heuristic(input: &Value) -> PriorityHeuristicConfig {
    PriorityHeuristicConfig {
        overrides: overrides(input),
        ..PriorityHeuristicConfig::default()
    }
}

/// Plans the `plan` input on the Rust side.
pub fn plan(input: &Value) -> PatchPlan {
    plan_patches(
        &data(&input["data"]),
        priority(&input["threshold"]),
        &heuristic(input),
        number(&input["max_depth"]),
    )
}

fn pair(patch: &FramePatch) -> Value {
    json!([path_to_json(patch.path()), tag_data(patch.value())])
}

fn patch_error(error: &PatchError) -> Value {
    match error {
        PatchError::KeyNotFound(key) => json!({ "err": "key_not_found", "key": key }),
        PatchError::IndexOutOfBounds { index, len } => {
            json!({ "err": "index_out_of_bounds", "index": index, "len": len })
        }
        PatchError::ExpectedObject => json!({ "err": "expected_object" }),
        PatchError::ExpectedArray => json!({ "err": "expected_array" }),
        other => panic!("`Set` cannot fail with {other:?}"),
    }
}

/// A reconstructor whose state is `state`, delivered as a skeleton frame.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn reconstructor(state: Value) -> JsonReconstructor {
    let mut client = JsonReconstructor::new();
    client.add_frame(PriorityStreamFrame::Skeleton {
        data: state,
        priority: Priority::CRITICAL,
        complete: true,
    });
    client
        .process_next_frame()
        .expect("a skeleton frame always applies");
    client
}

/// Delivers one `Set` as its own patch frame.
fn deliver(client: &mut JsonReconstructor, path: JsonPath, value: Value) -> Result<(), PatchError> {
    client.add_frame(PriorityStreamFrame::Patch {
        patches: vec![JsonPatch {
            patch: WirePatch::Set { path, value },
            priority: Priority::MEDIUM,
        }],
        priority: Priority::MEDIUM,
    });
    match client.process_next_frame() {
        Ok(_) => Ok(()),
        Err(pjson_rs::Error::Patch(error)) => Err(error),
        Err(other) => panic!("a patch frame failed with {other}"),
    }
}

fn apply_set(input: &Value) -> Value {
    let state = value(&input["state"]);
    let mut client = reconstructor(state.clone());
    match deliver(&mut client, path(&input["path"]), value(&input["value"])) {
        Ok(()) => encode(client.current_state()),
        Err(error) => {
            assert_eq!(
                encode(client.current_state()),
                encode(&state),
                "a failed `Set` changed the state"
            );
            patch_error(&error)
        }
    }
}

#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn reconstruct(input: &Value) -> Value {
    let plan = plan(input);
    let mut client =
        reconstructor(serde_json::to_value(&plan.skeleton).expect("finite data converts to Value"));
    let mut states = vec![encode(client.current_state())];
    for index in items(&input["order"]) {
        let (patch, _) = &plan.patches[number(index)];
        let value = serde_json::to_value(patch.value()).expect("finite data converts to Value");
        if let Err(error) = deliver(&mut client, patch.path().clone(), value) {
            return patch_error(&error);
        }
        states.push(encode(client.current_state()));
    }
    json!({ "states": states })
}

fn chunk(input: &Value) -> Value {
    let patches = items(&input["patches"])
        .iter()
        .map(|patch| {
            (
                FramePatch::set(path(&patch[0]), data(&patch[1])),
                priority(&patch[2]),
            )
        })
        .collect();
    let max_frames = frame_budget(input);
    Stream::chunk_patches_for_commit(patches, max_frames)
        .into_iter()
        .map(|(rank, patches)| json!([rank.value(), patches.iter().map(pair).collect::<Vec<_>>()]))
        .collect()
}

struct Epoch;

impl TimeProvider for Epoch {
    fn now(&self) -> Timestamp {
        Timestamp::UNIX_EPOCH
    }
}

#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn frames(input: &Value) -> Value {
    let config = StreamConfig {
        priority_rules: overrides(input),
    };
    let mut stream = Stream::with_clock(
        SessionId::new(),
        data(&input["data"]),
        config,
        Arc::new(Epoch),
    );
    stream.start_streaming().expect("a new stream starts");
    let plan = stream
        .plan_frames(priority(&input["threshold"]))
        .expect("a streaming stream plans");
    let max_frames = frame_budget(input);
    let frames = stream
        .commit_frame_plan(plan, max_frames)
        .expect("its own plan commits");
    frames
        .iter()
        .zip(1_u64..)
        .map(|(frame, sequence)| {
            assert_eq!(frame.sequence(), sequence, "sequences are consecutive");
            assert_eq!(
                frame.timestamp(),
                Timestamp::UNIX_EPOCH,
                "the clock is used"
            );
            let rank = frame.priority().value();
            match frame.body() {
                FrameBody::Skeleton(skeleton) => json!(["skeleton", rank, tag_data(skeleton)]),
                FrameBody::Patch(patches) => {
                    json!(["patch", rank, patches.iter().map(pair).collect::<Vec<_>>()])
                }
                FrameBody::Complete { .. } => json!(["complete", rank]),
                other => panic!("a plan produced {other:?}"),
            }
        })
        .collect()
}

/// Runs `op` on the Rust implementation.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn run(op: Op, input: &Value) -> Value {
    match op {
        Op::PathRender => json!(path(input).to_string()),
        Op::PathParse => match input
            .as_str()
            .expect("input is a string")
            .parse::<JsonPath>()
        {
            Ok(path) => path_to_json(&path),
            Err(_) => json!({ "err": "invalid_path" }),
        },
        Op::ApplySet => apply_set(input),
        Op::Skeleton => tag_data(&skeleton(
            &data(&input["data"]),
            number(&input["max_depth"]),
        )),
        Op::Plan => {
            let plan = plan(input);
            let patches: Vec<_> = plan
                .patches
                .iter()
                .map(|(patch, rank)| {
                    json!([
                        path_to_json(patch.path()),
                        tag_data(patch.value()),
                        rank.value()
                    ])
                })
                .collect();
            json!({
                "skeleton": tag_data(&plan.skeleton),
                "patches": patches,
                "withheld": plan.withheld,
            })
        }
        Op::Reconstruct => reconstruct(input),
        Op::Chunk => chunk(input),
        Op::Frames => frames(input),
    }
}
