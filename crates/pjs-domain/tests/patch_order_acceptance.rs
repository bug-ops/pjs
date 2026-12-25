//! Acceptance tests for #920 / FR-044-027: patch order is priority descending,
//! then path ascending (segment by segment, keys by UTF-8 bytes).
//!
//! Every test builds its maps afresh and has enough equal-priority siblings that
//! `HashMap` iteration order cannot satisfy it by chance.

use pjson_rs_domain::Stream;
use pjson_rs_domain::entities::frame::FramePatch;
use pjson_rs_domain::entities::stream::StreamConfig;
use pjson_rs_domain::services::{PriorityHeuristicConfig, plan_patches};
use pjson_rs_domain::value_objects::{JsonData, PathSegment, Priority, SessionId};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::BTreeSet;

/// Keys of equal priority, in UTF-8 byte order: digits, upper case, `_`,
/// lower case, non-ASCII.
const SORTED_KEYS: [&str; 16] = [
    "1", "10", "2", "A", "Ab", "B", "Z", "_", "a", "a b", "a.b", "aB", "ab", "b", "z", "\u{e9}",
];

fn flat_object(keys: &[&str]) -> Value {
    Value::Object(keys.iter().map(|k| ((*k).to_owned(), json!(1))).collect())
}

fn key_path(patch: &FramePatch) -> Vec<String> {
    patch
        .path()
        .segments()
        .iter()
        .map(|segment| match segment {
            PathSegment::Key(key) => key.clone(),
            PathSegment::Index(index) => format!("unexpected index {index}"),
        })
        .collect()
}

fn paths(patches: &[(FramePatch, Priority)]) -> Vec<Vec<String>> {
    patches.iter().map(|(patch, _)| key_path(patch)).collect()
}

fn planned(data: &Value, heuristic: &PriorityHeuristicConfig) -> Vec<(FramePatch, Priority)> {
    plan_patches(
        &JsonData::from(data.clone()),
        Priority::BACKGROUND,
        heuristic,
        64,
    )
    .patches
}

fn expected(paths: &[&[&str]]) -> Vec<Vec<String>> {
    paths
        .iter()
        .map(|path| path.iter().map(|key| (*key).to_owned()).collect())
        .collect()
}

fn assert_single_priority(patches: &[(FramePatch, Priority)]) {
    assert!(
        patches.windows(2).all(|pair| pair[0].1 == pair[1].1),
        "fixture must be a single priority tier: {patches:?}"
    );
}

#[test]
fn plan_patches_equal_priority_siblings_are_ordered_by_utf8_key_bytes() {
    let patches = planned(
        &flat_object(&SORTED_KEYS),
        &PriorityHeuristicConfig::default(),
    );

    assert_single_priority(&patches);
    let want: Vec<Vec<String>> = SORTED_KEYS.iter().map(|k| vec![(*k).to_owned()]).collect();
    assert_eq!(paths(&patches), want);
}

#[test]
fn plan_patches_keys_sharing_a_16_byte_prefix_are_ordered_by_full_key() {
    let keys = [
        "",
        "\0",
        "a",
        "a\0",
        "a\0\0",
        "customer_address",
        "customer_address\0",
        "customer_address_line1",
        "customer_address_line10",
        "customer_address_line2",
        "customer_address_line3",
        "\u{ffff}",
        "\u{10000}",
    ];

    let patches = planned(&flat_object(&keys), &PriorityHeuristicConfig::default());

    assert_single_priority(&patches);
    let want: Vec<Vec<String>> = keys.iter().map(|k| vec![(*k).to_owned()]).collect();
    assert_eq!(paths(&patches), want);
}

#[test]
fn plan_patches_equal_inputs_give_identical_plans() {
    let data = flat_object(&SORTED_KEYS);
    let heuristic = PriorityHeuristicConfig::default();
    let first = planned(&data, &heuristic);

    for _ in 0..20 {
        assert_eq!(planned(&data, &heuristic), first);
    }
}

#[test]
fn plan_patches_nested_objects_are_ordered_segment_by_segment() {
    let inner = flat_object(&["y", "x.y", "x", "X"]);
    let data = json!({"ab": inner, "a.b": inner, "a": inner, "B": inner});

    let patches = planned(&data, &PriorityHeuristicConfig::default());

    assert_single_priority(&patches);
    let want: Vec<Vec<String>> = ["B", "a", "a.b", "ab"]
        .iter()
        .flat_map(|outer| {
            ["X", "x", "x.y", "y"]
                .iter()
                .map(move |key| vec![(*outer).to_owned(), (*key).to_owned()])
        })
        .collect();
    assert_eq!(paths(&patches), want);
}

#[test]
fn plan_patches_orders_by_priority_then_path_across_depths() {
    let data = json!({
        "id": 1, "Id": 1, "ID": 1, "iD": 1,
        "c": {"id": 1, "debug": 1, "analytics": 1},
        "debug": 1, "Debug": 1, "logs": 1, "trace": 1,
        "name": 1, "Name": 1, "email": 1, "title": 1,
    });

    let patches = planned(&data, &PriorityHeuristicConfig::default());

    let got: Vec<(Priority, Vec<String>)> = patches
        .iter()
        .map(|(patch, priority)| (*priority, key_path(patch)))
        .collect();
    let want: Vec<(Priority, Vec<String>)> = [
        (
            Priority::CRITICAL,
            expected(&[&["ID"], &["Id"], &["c", "id"], &["iD"], &["id"]]),
        ),
        (
            Priority::HIGH,
            expected(&[&["Name"], &["email"], &["name"], &["title"]]),
        ),
        (
            Priority::BACKGROUND,
            expected(&[
                &["Debug"],
                &["c", "analytics"],
                &["c", "debug"],
                &["debug"],
                &["logs"],
                &["trace"],
            ]),
        ),
    ]
    .into_iter()
    .flat_map(|(priority, tier)| tier.into_iter().map(move |path| (priority, path)))
    .collect();
    assert_eq!(got, want);
}

#[test]
fn extract_prioritized_patches_orders_equal_priorities_by_path() {
    let mut stream = Stream::new(
        SessionId::new(),
        JsonData::from(flat_object(&SORTED_KEYS)),
        StreamConfig::default(),
    );
    stream.start_streaming().expect("fresh stream starts");

    let patches = stream
        .extract_prioritized_patches(Priority::BACKGROUND)
        .expect("patches");

    let want: Vec<Vec<String>> = SORTED_KEYS.iter().map(|k| vec![(*k).to_owned()]).collect();
    assert_eq!(paths(&patches), want);
}

/// Keys that tie on the first 16 or 32 bytes, are prefixes of one another, or
/// split a multibyte character at byte 16.
fn colliding_key() -> impl Strategy<Value = String> {
    let prefix = prop::sample::select(vec![
        "",
        "customer_address",
        "customer_address_line_",
        "fifteen_bytes__\u{e9}",
        "https://example.com/api/v1/resources/",
    ]);
    (prefix, "[ab\0\u{e9}\u{20ac}]{0,20}").prop_map(|(prefix, tail)| format!("{prefix}{tail}"))
}

proptest! {
    #[test]
    fn plan_patches_order_equals_a_plain_byte_sort_of_the_keys(
        keys in prop::collection::btree_set(colliding_key(), 1..64),
    ) {
        let data = Value::Object(keys.iter().map(|k| (k.clone(), json!(1))).collect());

        let got: Vec<(Priority, String)> = planned(&data, &PriorityHeuristicConfig::default())
            .iter()
            .map(|(patch, priority)| (*priority, key_path(patch).concat()))
            .collect();

        let mut want = got.clone();
        want.sort_by(|a, b| (Reverse(a.0), a.1.as_bytes()).cmp(&(Reverse(b.0), b.1.as_bytes())));
        prop_assert_eq!(&got, &want);
        let delivered: BTreeSet<String> = got.into_iter().map(|(_, key)| key).collect();
        prop_assert_eq!(delivered, keys);
    }
}
