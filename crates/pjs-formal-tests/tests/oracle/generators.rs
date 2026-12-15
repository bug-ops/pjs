//! Generators of oracle inputs.

use std::collections::HashMap;

use pjs_formal_tests::path_to_json;
use pjson_rs_domain::services::{ValueShape, compute_priority};
use pjson_rs_domain::value_objects::{JsonData, JsonPath, PathSegment};
use proptest::prelude::*;
use proptest::sample::Index;
use serde_json::{Value, json};

use super::rust;
use crate::common::{arb_key, arb_path};

/// Few keys, so that overrides hit, priorities tie and paths collide; several pairs order
/// differently by bytes than by case or UTF-16.
const KEYS: &[&str] = &[
    "a", "b", "z", "id", "ID", "name", "items", "logs", "", "a.b", "é", "\u{ffff}", "😀",
];

const PRIORITIES: &[u8] = &[1, 50, 79, 80, 81, 255];

fn arb_doc_key() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => prop::sample::select(KEYS).prop_map(str::to_owned),
        1 => arb_key(),
    ]
}

fn arb_scalar() -> impl Strategy<Value = JsonData> {
    prop_oneof![
        Just(JsonData::Null),
        any::<bool>().prop_map(JsonData::from),
        prop::sample::select(&[0_i64, 1, -7, i64::MIN, i64::MAX][..]).prop_map(JsonData::from),
        Just(JsonData::from(u64::MAX)),
        prop::sample::select(&[0.0_f64, -0.0, 1.5, 1e300][..])
            .prop_filter_map("finite float", |f| JsonData::float(f).ok()),
        arb_doc_key().prop_map(JsonData::from),
    ]
}

fn object_of(
    value: impl Strategy<Value = JsonData>,
    size: std::ops::Range<usize>,
) -> impl Strategy<Value = JsonData> {
    prop::collection::hash_map(arb_doc_key(), value, size).prop_map(JsonData::Object)
}

fn arb_node() -> impl Strategy<Value = JsonData> {
    arb_scalar().prop_recursive(7, 40, 5, |inner| {
        prop_oneof![
            1 => prop::collection::vec(inner.clone(), 0..4).prop_map(JsonData::Array),
            3 => object_of(inner, 0..5),
        ]
    })
}

/// Mostly non-empty objects, sometimes a scalar, array or empty object root.
pub fn arb_doc() -> impl Strategy<Value = JsonData> {
    prop_oneof![
        6 => object_of(arb_node(), 1..6),
        1 => arb_node(),
        1 => Just(JsonData::Object(HashMap::new())),
    ]
}

/// A chain of 60 to 90 objects, with a sibling at some levels.
pub fn arb_deep_doc() -> impl Strategy<Value = JsonData> {
    let level = prop::option::weighted(0.15, (arb_doc_key(), arb_scalar()));
    (arb_node(), prop::collection::vec(level, 60..90)).prop_map(|(leaf, levels)| {
        levels.into_iter().fold(leaf, |inner, sibling| {
            let mut object: HashMap<String, JsonData> = sibling.into_iter().collect();
            object.insert("n".to_owned(), inner);
            JsonData::Object(object)
        })
    })
}

fn arb_overrides() -> impl Strategy<Value = Value> {
    prop::collection::btree_map(
        prop::sample::select(KEYS).prop_map(str::to_owned),
        prop::sample::select(PRIORITIES),
        0..5,
    )
    .prop_map(|rules| json!(rules))
}

/// The priority of the root and of every path reachable through object members.
pub fn table(input: &Value) -> Value {
    let config = rust::heuristic(input);
    let mut entries = Vec::new();
    let mut pending = vec![(JsonPath::root(), rust::data(&input["data"]))];
    while let Some((path, node)) = pending.pop() {
        let rank = compute_priority(&config, &path, ValueShape::from(&node));
        entries.push(json!([path_to_json(&path), rank.value()]));
        if let JsonData::Object(members) = node {
            pending.extend(
                members
                    .into_iter()
                    .map(|(key, value)| (path.append_key(&key), value)),
            );
        }
    }
    Value::Array(entries)
}

fn arb_threshold() -> impl Strategy<Value = u8> {
    prop_oneof![
        3 => Just(1),
        1 => Just(255),
        6 => prop::sample::select(&[50_u8, 51, 79, 80, 81, 90, 100, 105, 110][..]),
    ]
}

fn plan_input_of(
    doc: impl Strategy<Value = JsonData>,
    max_depth: &'static [u64],
) -> impl Strategy<Value = Value> {
    (
        doc,
        arb_overrides(),
        arb_threshold(),
        prop::sample::select(max_depth),
    )
        .prop_map(|(doc, overrides, threshold, max_depth)| {
            let mut input = json!({
                "data": rust::tag_data(&doc),
                "overrides": overrides,
                "threshold": threshold,
                "max_depth": max_depth,
            });
            input["table"] = table(&input);
            input
        })
}

/// `plan` inputs: shallow documents with every small `max_depth`, and documents deeper than the
/// cap with `max_depth` around and above it.
pub fn arb_plan_input() -> impl Strategy<Value = Value> {
    prop_oneof![
        5 => plan_input_of(arb_doc(), &[0, 1, 2, 3, 4, 64]),
        1 => plan_input_of(arb_deep_doc(), &[4, 63, 64, 65, 100, u64::MAX]),
    ]
}

/// `skeleton` has no depth cap, so deep documents also get limits above 64.
pub fn arb_skeleton_input() -> impl Strategy<Value = Value> {
    let input = |doc: JsonData, max_depth: u64| json!({ "data": rust::tag_data(&doc), "max_depth": max_depth });
    prop_oneof![
        4 => (arb_doc(), prop::sample::select(&[0_u64, 1, 2, 3, 4, 64][..]))
            .prop_map(move |(d, m)| input(d, m)),
        1 => (arb_deep_doc(), prop::sample::select(&[64_u64, 65, 75, 100, u64::MAX][..]))
            .prop_map(move |(d, m)| input(d, m)),
    ]
}

/// A plan input plus distinct patch indices: a permutation of all of them or of a subset.
pub fn arb_reconstruct_input() -> impl Strategy<Value = Value> {
    arb_plan_input().prop_flat_map(|input| {
        let count = rust::plan(&input).patches.len();
        let shuffled = Just((0..count).collect::<Vec<_>>()).prop_shuffle();
        let length = prop_oneof![Just(count), 0..=count];
        (shuffled, length).prop_map(move |(mut order, length)| {
            order.truncate(length);
            let mut input = input.clone();
            input["order"] = json!(order);
            input
        })
    })
}

/// `chunk` inputs with arbitrary, unsorted patches.
pub fn arb_chunk_input() -> impl Strategy<Value = Value> {
    let patch = (arb_path(), arb_node(), prop::sample::select(PRIORITIES))
        .prop_map(|(path, value, rank)| json!([path_to_json(&path), rust::tag_data(&value), rank]));
    let max_frames = prop_oneof![
        4 => 1_u64..8,
        1 => prop::sample::select(&[1_u64, 100, 4_294_967_295][..]),
    ];
    (prop::collection::vec(patch, 0..24), max_frames)
        .prop_map(|(patches, max_frames)| json!({ "patches": patches, "max_frames": max_frames }))
}

/// `frames` inputs, deep documents included.
pub fn arb_frames_input() -> impl Strategy<Value = Value> {
    let doc = prop_oneof![5 => arb_doc(), 1 => arb_deep_doc()];
    (doc, arb_overrides(), arb_threshold(), 1_u64..6).prop_map(
        |(doc, overrides, threshold, max_frames)| {
            let mut input = json!({
                "data": rust::tag_data(&doc),
                "overrides": overrides,
                "threshold": threshold,
                "max_frames": max_frames,
            });
            input["table"] = table(&input);
            input
        },
    )
}

/// How a path that resolves in the state is turned into the target of a `Set`.
#[derive(Debug, Clone)]
enum Twist {
    Keep,
    /// Appends one segment.
    Extend(PathSegment),
    /// Replaces the last segment.
    Replace(PathSegment),
    /// Replaces the last index by one past the end of its array, plus this.
    PastTheEnd(usize),
    Unrelated(JsonPath),
}

fn arb_segment() -> impl Strategy<Value = PathSegment> {
    prop_oneof![
        arb_doc_key().prop_map(PathSegment::Key),
        prop::sample::select(&[0, 1, 2, 3, usize::MAX][..]).prop_map(PathSegment::Index),
    ]
}

/// Follows `picks` down from `state`; returns the path and the length of the last array met.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn walk(state: &JsonData, picks: &[Index]) -> (Vec<PathSegment>, usize) {
    let mut node = state;
    let mut path = Vec::new();
    let mut length = 0;
    for pick in picks {
        match node {
            JsonData::Object(members) if !members.is_empty() => {
                let mut keys: Vec<_> = members.keys().collect();
                keys.sort_unstable();
                let key = *pick.get(&keys);
                node = members.get(key).expect("the key was just listed");
                path.push(PathSegment::Key(key.clone()));
            }
            JsonData::Array(items) if !items.is_empty() => {
                let index = pick.index(items.len());
                length = items.len();
                node = &items[index];
                path.push(PathSegment::Index(index));
            }
            _ => break,
        }
    }
    (path, length)
}

/// `apply_set` inputs whose paths mostly start along the state.
pub fn arb_apply_set_input() -> impl Strategy<Value = Value> {
    let twist = prop_oneof![
        4 => Just(Twist::Keep),
        3 => arb_segment().prop_map(Twist::Extend),
        3 => arb_segment().prop_map(Twist::Replace),
        2 => (0_usize..2).prop_map(Twist::PastTheEnd),
        1 => arb_path().prop_map(Twist::Unrelated),
    ];
    (
        arb_doc(),
        prop::collection::vec(any::<Index>(), 0..5),
        twist,
        arb_node(),
    )
        .prop_map(|(state, picks, twist, value)| {
            let (mut path, length) = walk(&state, &picks);
            match twist {
                Twist::Keep => {}
                Twist::Extend(segment) => path.push(segment),
                Twist::Replace(segment) => {
                    path.pop();
                    path.push(segment);
                }
                Twist::PastTheEnd(extra) => {
                    if matches!(path.last(), Some(PathSegment::Index(_))) {
                        path.pop();
                    }
                    path.push(PathSegment::Index(length + extra));
                }
                Twist::Unrelated(other) => path = other.segments().to_vec(),
            }
            json!({
                "state": rust::tag_data(&state),
                "path": path_to_json(&JsonPath::from_segments(path)),
                "value": rust::tag_data(&value),
            })
        })
}
