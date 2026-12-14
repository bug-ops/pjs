//! Requirements checked on the Rust outputs alone, so they hold independently of the model.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use pjs_formal_tests::encode;
use pjson_rs_domain::services::PatchPlan;
use pjson_rs_domain::value_objects::{JsonPath, PathSegment};
use proptest::prelude::*;
use serde_json::{Value, json};

use super::{Op, rust};

/// The deepest path a plan may address (FR-082-003).
pub const DEPTH_CAP: usize = 64;

/// Container nesting depth: a scalar is 0.
pub fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Object(members) => 1 + members.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// Every patch path is at most `min(max_depth, 64)` segments long.
pub fn check_path_lengths(paths: &[JsonPath], max_depth: usize) -> Result<(), TestCaseError> {
    for path in paths {
        prop_assert!(
            path.depth() <= max_depth.min(DEPTH_CAP),
            "patch path {path} is longer than the limit {max_depth}"
        );
    }
    Ok(())
}

fn get<'a>(value: &'a Value, path: &[PathSegment]) -> Option<&'a Value> {
    path.iter().try_fold(value, |node, segment| match segment {
        PathSegment::Key(key) => node.get(key.as_str()),
        PathSegment::Index(index) => node.get(*index),
    })
}

/// A path segment in the patch order of FR-044-027: indices first, keys by their UTF-8 bytes.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Ranked<'a> {
    Index(usize),
    Key(&'a [u8]),
}

fn ranked(path: &JsonPath) -> Vec<Ranked<'_>> {
    path.segments()
        .iter()
        .map(|segment| match segment {
            PathSegment::Index(index) => Ranked::Index(*index),
            PathSegment::Key(key) => Ranked::Key(key.as_bytes()),
        })
        .collect()
}

/// Patches are ordered by priority descending, then path ascending, without repeats
/// (FR-044-027), and the skeleton has a place for each of them (FR-044-026).
pub fn check_patch_order_and_admission(plan: &PatchPlan) -> Result<(), TestCaseError> {
    for pair in plan.patches.windows(2) {
        let [(first, first_rank), (next, next_rank)] = pair else {
            continue;
        };
        prop_assert!(
            (Reverse(first_rank), ranked(first.path())) < (Reverse(next_rank), ranked(next.path())),
            "patch {} comes before {}",
            first.path(),
            next.path()
        );
    }
    let skeleton = serde_json::to_value(&plan.skeleton)
        .map_err(|error| TestCaseError::fail(error.to_string()))?;
    for (patch, _) in &plan.patches {
        prop_assert!(
            get(&skeleton, patch.path().segments()).is_some(),
            "the skeleton does not admit {}",
            patch.path()
        );
    }
    Ok(())
}

fn tagged(value: Option<&Value>) -> Option<Value> {
    value.map(encode)
}

/// Below `at`, every path incomparable with all applied paths keeps its skeleton value.
fn check_untouched(
    state: Option<&Value>,
    skeleton: Option<&Value>,
    at: &mut Vec<PathSegment>,
    applied: &[&[PathSegment]],
) -> Result<(), TestCaseError> {
    if applied.contains(&at.as_slice()) {
        return Ok(());
    }
    if !applied.iter().any(|path| path.starts_with(at)) {
        prop_assert_eq!(
            tagged(state),
            tagged(skeleton),
            "untouched path {:?} changed",
            at
        );
        return Ok(());
    }
    let (Some(Value::Object(state)), Some(Value::Object(skeleton))) = (state, skeleton) else {
        return Err(TestCaseError::fail(format!(
            "an applied path goes through a non-object at {at:?}"
        )));
    };
    let keys: BTreeSet<_> = state.keys().chain(skeleton.keys()).collect();
    for key in keys {
        at.push(PathSegment::Key(key.clone()));
        check_untouched(state.get(key), skeleton.get(key), at, applied)?;
        at.pop();
    }
    Ok(())
}

/// Every non-object value or empty object of the result lies at or below a delivered path,
/// except an undelivered root.
fn check_projection(
    result: &Value,
    root_without_patches: &Value,
    at: &mut Vec<PathSegment>,
    delivered: &[&[PathSegment]],
) -> Result<(), TestCaseError> {
    if delivered.contains(&at.as_slice()) {
        return Ok(());
    }
    match result {
        Value::Object(members) if !members.is_empty() => {
            for (key, member) in members {
                at.push(PathSegment::Key(key.clone()));
                check_projection(member, root_without_patches, at, delivered)?;
                at.pop();
            }
        }
        other => {
            prop_assert!(at.is_empty(), "undelivered value {other} at {at:?}");
            prop_assert_eq!(
                encode(other),
                encode(root_without_patches),
                "undelivered root"
            );
        }
    }
    Ok(())
}

/// The clauses of FR-082-002 and FR-082-003 on one trajectory of states.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
pub fn check_trajectory(input: &Value, output: &Value) -> Result<(), TestCaseError> {
    let source = rust::value(&input["data"]);
    let max_depth = rust::number(&input["max_depth"]);
    let plan = rust::plan(input);
    let paths: Vec<JsonPath> = plan.patches.iter().map(|(p, _)| p.path().clone()).collect();
    let skeleton = serde_json::to_value(&plan.skeleton).expect("finite data");
    let order: Vec<usize> = rust::items(&input["order"])
        .iter()
        .map(rust::number)
        .collect();

    prop_assert!(output.get("states").is_some(), "a `Set` failed: {}", output);
    let states: Vec<Value> = rust::items(&output["states"])
        .iter()
        .map(rust::value)
        .collect();
    prop_assert_eq!(states.len(), order.len() + 1);
    check_path_lengths(&paths, max_depth)?;

    for (applied_count, state) in states.iter().enumerate() {
        prop_assert!(
            depth(state) <= depth(&source),
            "a state is deeper than the source"
        );
        let applied: Vec<_> = order[..applied_count]
            .iter()
            .map(|&index| paths[index].segments())
            .collect();
        for path in &applied {
            prop_assert_eq!(
                tagged(get(state, path)),
                tagged(get(&source, path)),
                "applied path {:?} differs from the source",
                path
            );
        }
        check_untouched(Some(state), Some(&skeleton), &mut Vec::new(), &applied)?;
    }

    if order.len() != paths.len() {
        return Ok(());
    }
    let result = states.last().expect("there is at least the skeleton");
    let delivered: Vec<_> = paths.iter().map(JsonPath::segments).collect();
    let empty_root = if source.is_object() && max_depth > 0 {
        json!({})
    } else {
        Value::Null
    };
    check_projection(result, &empty_root, &mut Vec::new(), &delivered)?;
    if !plan.withheld {
        prop_assert_eq!(encode(result), encode(&source), "full delivery");
    }
    let mut in_plan_order = input.clone();
    in_plan_order["order"] = json!((0..paths.len()).collect::<Vec<_>>());
    let reference = rust::run(Op::Reconstruct, &in_plan_order);
    prop_assert_eq!(
        rust::items(&output["states"]).last(),
        rust::items(&reference["states"]).last(),
        "the result depends on the order"
    );
    Ok(())
}
