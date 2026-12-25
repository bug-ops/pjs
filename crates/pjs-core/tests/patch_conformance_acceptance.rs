//! Shared patch cases for #925, run here through `JsonReconstructor` and in
//! `crates/pjs-js-client` through the TypeScript `JsonReconstructor`.
//!
//! A case either expects one result of both appliers, or names one of the
//! accepted differences of spec 073 and states the result of each side.

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use pjson_rs::Error;
use pjson_rs::domain::value_objects::{JsonPath, PathSegment, Priority};
use pjson_rs::error::PatchError;
use pjson_rs::stream::JsonReconstructor;
use pjson_rs::stream::patch::WirePatch;
use pjson_rs::stream::priority::{JsonPatch, PriorityStreamFrame};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const CASES: &str = include_str!("fixtures/patch_conformance.jsonl");

/// The closed set of accepted differences; the depth limit of spec 073 has no
/// case because `reconstructor_has_no_depth_limit` already covers this side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Difference {
    FailingPatch,
    SetCreatesParents,
    ScalarAppend,
    Delete,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Rejection {
    KeyNotFound,
    IndexOutOfBounds,
    ExpectedObject,
    ExpectedArray,
    ExpectedString,
    NotAWirePatch,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    op: String,
    path: String,
    #[serde(default)]
    value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    state: Value,
    skipped: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RustResult {
    state: Value,
    error: Rejection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    name: String,
    start: Value,
    patches: Vec<Patch>,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Differing {
    name: String,
    start: Value,
    patches: Vec<Patch>,
    difference: Difference,
    rust: RustResult,
    #[serde(rename = "client")]
    _client: IgnoredAny,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Case {
    Shared(Shared),
    Differing(Differing),
}

fn cases() -> impl Iterator<Item = Case> {
    CASES.lines().map(|line| {
        serde_json::from_str(line).unwrap_or_else(|error| panic!("bad case {line}: {error}"))
    })
}

fn wire_patch(patch: &Patch) -> Option<JsonPatch> {
    let path = JsonPath::new(patch.path.as_str()).expect("valid path");
    let segments: Vec<Value> = path
        .segments()
        .iter()
        .map(|segment| match segment {
            PathSegment::Key(key) => json!(key),
            PathSegment::Index(index) => json!(index),
        })
        .collect();
    let wire: WirePatch = serde_json::from_value(json!([patch.op, segments, patch.value])).ok()?;
    Some(JsonPatch {
        patch: wire,
        priority: Priority::HIGH,
    })
}

fn rejection(error: Error) -> Rejection {
    let Error::Patch(error) = error else {
        panic!("not a patch error: {error}");
    };
    match error {
        PatchError::KeyNotFound(_) => Rejection::KeyNotFound,
        PatchError::IndexOutOfBounds { .. } => Rejection::IndexOutOfBounds,
        PatchError::ExpectedObject => Rejection::ExpectedObject,
        PatchError::ExpectedArray => Rejection::ExpectedArray,
        PatchError::ExpectedString => Rejection::ExpectedString,
        other => panic!("unexpected patch error: {other}"),
    }
}

/// Applies the patches as one frame; a frame that does not decode changes nothing.
fn run(start: Value, patches: &[Patch]) -> (Value, Option<Rejection>) {
    let mut reconstructor = JsonReconstructor::new();
    reconstructor.add_frame(PriorityStreamFrame::Skeleton {
        data: start,
        priority: Priority::CRITICAL,
        complete: false,
    });
    reconstructor
        .process_all_frames()
        .expect("skeleton applies");

    let error = match patches.iter().map(wire_patch).collect::<Option<Vec<_>>>() {
        None => Some(Rejection::NotAWirePatch),
        Some(patches) => {
            reconstructor.add_frame(PriorityStreamFrame::Patch {
                patches,
                priority: Priority::HIGH,
            });
            reconstructor.process_all_frames().err().map(rejection)
        }
    };
    (reconstructor.current_state().clone(), error)
}

#[test]
fn reconstructor_matches_the_shared_cases() {
    let mut names = BTreeSet::new();
    let mut differences = BTreeSet::new();

    for case in cases() {
        let name = match case {
            Case::Shared(case) => {
                let (state, error) = run(case.start, &case.patches);
                assert_eq!(state, case.expected.state, "{}", case.name);
                assert_eq!(
                    error.is_some(),
                    case.expected.skipped > 0,
                    "{}: {error:?}",
                    case.name
                );
                case.name
            }
            Case::Differing(case) => {
                let (state, error) = run(case.start, &case.patches);
                assert_eq!(state, case.rust.state, "{}", case.name);
                assert_eq!(error, Some(case.rust.error), "{}", case.name);
                differences.insert(case.difference);
                case.name
            }
        };
        assert!(names.insert(name.clone()), "duplicate case name: {name}");
    }

    assert_eq!(
        differences,
        BTreeSet::from([
            Difference::FailingPatch,
            Difference::SetCreatesParents,
            Difference::ScalarAppend,
            Difference::Delete,
        ]),
        "every accepted difference needs a case"
    );
}
