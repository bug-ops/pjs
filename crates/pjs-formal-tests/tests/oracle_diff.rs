//! Differential test: the Rust implementation against the Lean reference model.
//!
//! The Lean oracle (`formal/.lake/build/bin/oracle`, built by `lake build` in `formal/`) reads
//! one JSON request per line and answers `{"ok": <output>}` or `{"error": "<message>"}`. The
//! tests are ignored by default, so `cargo test` needs no Lean toolchain; run them with
//! `--ignored`. `FORMAL_ORACLE` overrides the binary path, a relative one against the workspace
//! root; `PROPTEST_CASES` sets the case count.

mod common;
mod oracle;

use common::{SPECIAL_KEYS, arb_path};
use oracle::generators::{
    arb_apply_set_input, arb_chunk_input, arb_frames_input, arb_plan_input, arb_reconstruct_input,
    arb_skeleton_input, table,
};
use oracle::properties::{
    DEPTH_CAP, check_patch_order_and_admission, check_path_lengths, check_trajectory, depth,
};
use oracle::{Coverage, Op, Oracle, OracleError, agree, parse_deep, rust, witnesses};
use pjs_formal_tests::{encode, path_to_json};
use pjson_rs_domain::value_objects::{JsonPath, PathSegment};
use proptest::prelude::*;
use serde_json::{Value, json};

/// Inputs on which Rust and the model once disagreed: `(op, JSON input)`, kept forever.
const REGRESSIONS: &[(Op, &str)] = &[];

/// Pieces of the path grammar and near misses, so both accepted and rejected texts are frequent.
fn arb_fragment() -> impl Strategy<Value = String> {
    const GRAMMAR: &[&str] = &[
        "$",
        ".",
        "[",
        "]",
        "[\"",
        "\"]",
        "\"",
        "\\",
        "\\\"",
        "\\\\",
        "\\n",
        "\\b",
        "\\f",
        "\\t",
        "\\r",
        "\\u0008",
        "\\u000c",
        "\\/",
        "\\u",
        "\\u0000",
        "\\u001f",
        "\\u001F",
        "\\u0041",
        "\\u000a",
        "\\ud800",
        "a",
        "x1",
        " ",
        "0",
        "1",
        "007",
        "-1",
        "+1",
        "[0]",
        "[18446744073709551615]",
        "[18446744073709551616]",
        "[99999999999999999999999999]",
    ];
    prop_oneof![
        4 => prop::sample::select(GRAMMAR).prop_map(str::to_owned),
        1 => prop::sample::select(SPECIAL_KEYS).prop_map(str::to_owned),
        1 => any::<char>().prop_map(String::from),
    ]
}

fn arb_path_text() -> impl Strategy<Value = String> {
    let fragments = || prop::collection::vec(arb_fragment(), 0..8).prop_map(|f| f.concat());
    prop_oneof![
        any::<String>(),
        fragments(),
        fragments().prop_map(|tail| format!("${tail}")),
        arb_path().prop_map(|path| path.to_string()),
        (arb_path(), arb_fragment(), any::<prop::sample::Index>()).prop_map(
            |(path, fragment, at)| {
                let mut text = path.to_string();
                let cuts: Vec<usize> = text
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain([text.len()])
                    .collect();
                text.insert_str(*at.get(&cuts), &fragment);
                text
            }
        ),
    ]
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_render_agrees_with_the_model() {
    agree(
        Op::PathRender,
        &[],
        arb_path().prop_map(|path| path_to_json(&path)),
        |_, _| Ok(()),
    );
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_parse_agrees_with_the_model() {
    agree(
        Op::PathParse,
        &[],
        arb_path_text().prop_map(Value::from),
        |_, _| Ok(()),
    );
}

/// A reply or regression input is one JSON value and nothing else.
#[test]
fn test_parse_deep_trailing_or_missing_value_is_an_error() {
    assert!(parse_deep("[1]\n").is_ok());
    for text in ["", "\n", "1 2", "{} x", "[1]]"] {
        assert!(parse_deep(text).is_err(), "accepted {text:?}");
    }
}

/// Every row of the FR-042-011 escape table, and each spelling that is not its canonical one.
#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_path_escapes_agree_with_the_model() {
    let mut oracle = Oracle::spawn();
    let mut check = |op: Op, input: Value| {
        oracle.assert_agrees(op, &input);
    };
    for c in '\0'..='\u{7f}' {
        // The leading `.` makes the key non-plain, so it is written quoted and escaped.
        let path = JsonPath::from_segments([PathSegment::Key(format!(".{c}"))]);
        check(Op::PathRender, path_to_json(&path));
        check(Op::PathParse, json!(path.to_string()));
        for literal in [
            format!("{c}"),
            format!("\\{c}"),
            format!("\\u{:04x}", u32::from(c)),
            format!("\\u{:04X}", u32::from(c)),
        ] {
            check(Op::PathParse, json!(format!("$[\".{literal}\"]")));
        }
    }
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_regressions_agree_with_the_model() {
    let mut oracle = Oracle::spawn();
    for &(op, input) in REGRESSIONS {
        let input = parse_deep(input).expect("regression input is JSON");
        oracle.assert_agrees(op, &input);
    }
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_apply_set_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::ApplySet,
        &witnesses::apply_set(),
        arb_apply_set_input(),
        |input, output| {
            let error = output.get("err").and_then(Value::as_str);
            seen.hit("applied", error.is_none());
            seen.hit("root", input["path"] == json!([]));
            seen.hit("key_not_found", error == Some("key_not_found"));
            seen.hit("index_out_of_bounds", error == Some("index_out_of_bounds"));
            seen.hit("expected_object", error == Some("expected_object"));
            seen.hit("expected_array", error == Some("expected_array"));
            Ok(())
        },
    );
    seen.require(&[
        "applied",
        "root",
        "key_not_found",
        "index_out_of_bounds",
        "expected_object",
        "expected_array",
    ]);
}

/// Every path of up to three segments over a small state, so that each rule of `Set` and each
/// insertion position of a new key is compared on every run.
#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_apply_set_every_short_path_agrees_with_the_model() {
    let mut oracle = Oracle::spawn();
    let state = encode(&json!({
        "b": {"b": 1, "d": [true, {"b": null}]},
        "d": [[0.5], {}],
        "\u{ffff}": "s",
    }));
    let value = encode(&json!({"new": -0.0}));
    let segments: Vec<PathSegment> = ["", "a", "b", "c", "d", "e", "\u{ffff}", "😀"]
        .into_iter()
        .map(|key| PathSegment::Key(key.to_owned()))
        .chain([0, 1, 2, 3].into_iter().map(PathSegment::Index))
        .collect();
    let mut paths = vec![Vec::new()];
    let mut longest = paths.clone();
    for _ in 0..3 {
        longest = longest
            .iter()
            .flat_map(|path| {
                segments.iter().map(move |segment| {
                    let mut next = path.clone();
                    next.push(segment.clone());
                    next
                })
            })
            .collect();
        paths.extend(longest.iter().cloned());
    }
    for path in paths {
        let path = path_to_json(&JsonPath::from_segments(path));
        let input = json!({ "state": state, "path": path, "value": value });
        oracle.assert_agrees(Op::ApplySet, &input);
    }
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_skeleton_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::Skeleton,
        &witnesses::skeleton(),
        arb_skeleton_input(),
        |input, output| {
            let source = rust::value(&input["data"]);
            let skeleton = rust::value(output);
            let max_depth = rust::number(&input["max_depth"]);
            prop_assert!(depth(&skeleton) <= depth(&source));
            seen.hit("depth_zero", max_depth == 0);
            seen.hit("truncated", max_depth > 0 && depth(&source) > max_depth);
            seen.hit("above_the_cap", depth(&skeleton) > DEPTH_CAP);
            seen.hit("array_root", source.is_array() && max_depth > 0);
            Ok(())
        },
    );
    seen.require(&["depth_zero", "truncated", "above_the_cap", "array_root"]);
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_plan_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::Plan,
        &witnesses::plan(),
        arb_plan_input(),
        |input, _| {
            let source = rust::value(&input["data"]);
            let max_depth = rust::number(&input["max_depth"]);
            let plan = rust::plan(input);
            let paths: Vec<JsonPath> = plan.patches.iter().map(|(p, _)| p.path().clone()).collect();
            check_path_lengths(&paths, max_depth)?;
            check_patch_order_and_admission(&plan)?;
            let ranks: Vec<_> = plan.patches.iter().map(|(_, rank)| *rank).collect();
            seen.hit("withheld", plan.withheld);
            seen.hit("nothing_withheld", !plan.withheld);
            seen.hit("partly_delivered", plan.withheld && !ranks.is_empty());
            seen.hit("nothing_delivered", ranks.is_empty());
            seen.hit("tie", ranks.windows(2).any(|w| w[0] == w[1]));
            seen.hit("two_ranks", ranks.windows(2).any(|w| w[0] > w[1]));
            seen.hit(
                "capped",
                max_depth > DEPTH_CAP && paths.iter().any(|p| p.depth() == DEPTH_CAP),
            );
            seen.hit("deep_source", depth(&source) > DEPTH_CAP);
            Ok(())
        },
    );
    seen.require(&[
        "withheld",
        "nothing_withheld",
        "partly_delivered",
        "nothing_delivered",
        "tie",
        "two_ranks",
        "capped",
        "deep_source",
    ]);
}

/// A frontier path missing from the priority table is a protocol error, not a default priority.
#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_plan_missing_priority_is_a_protocol_error() {
    let mut oracle = Oracle::spawn();
    let data = encode(&json!({"a": {"b": 1}, "c": [2]}));
    let mut input = json!({ "data": data, "threshold": 1, "max_depth": 64, "max_frames": 1 });
    let complete = table(&input);
    for op in [Op::Plan, Op::Frames] {
        input["table"] = complete.clone();
        oracle.call(op, &input).expect("the full table is accepted");
        for needed in [json!(["a", "b"]), json!(["c"])] {
            input["table"] = rust::items(&complete)
                .iter()
                .filter(|entry| entry[0] != needed)
                .cloned()
                .collect();
            let reply = oracle.call(op, &input);
            assert!(
                matches!(&reply, Err(OracleError::Rejected(_))),
                "{} without {needed}: {reply:?}",
                op.name()
            );
        }
    }
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_reconstruct_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::Reconstruct,
        &witnesses::reconstruct(),
        arb_reconstruct_input(),
        |input, output| {
            check_trajectory(input, output)?;
            let plan = rust::plan(input);
            let order: Vec<usize> = rust::items(&input["order"])
                .iter()
                .map(rust::number)
                .collect();
            let full = order.len() == plan.patches.len();
            let reordered = order.windows(2).any(|w| w[0] > w[1]);
            seen.hit("full_permutation", full && reordered);
            seen.hit("proper_subset", !full && reordered);
            seen.hit("withheld", full && plan.withheld);
            seen.hit("complete_delivery", full && !plan.withheld);
            seen.hit(
                "deep",
                plan.patches
                    .iter()
                    .any(|(p, _)| p.path().depth() == DEPTH_CAP),
            );
            Ok(())
        },
    );
    seen.require(&[
        "full_permutation",
        "proper_subset",
        "withheld",
        "complete_delivery",
        "deep",
    ]);
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_chunk_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::Chunk,
        &witnesses::chunk(),
        arb_chunk_input(),
        |input, output| {
            let patches = rust::items(&input["patches"]);
            let max_frames = rust::number(&input["max_frames"]);
            let chunks = rust::items(output);
            prop_assert!(chunks.len() <= max_frames);
            let mut rest = patches.iter();
            for chunk in chunks {
                let members = rust::items(&chunk[1]);
                prop_assert!(!members.is_empty(), "an empty chunk");
                let mut highest = 0;
                for member in members {
                    let patch = rest.next().expect("chunks hold no extra patch");
                    prop_assert_eq!(&member[0], &patch[0]);
                    prop_assert_eq!(&member[1], &patch[1]);
                    highest = highest.max(rust::number(&patch[2]));
                }
                prop_assert_eq!(rust::number(&chunk[0]), highest, "chunk priority");
            }
            prop_assert!(rest.next().is_none(), "a patch is missing from the chunks");
            seen.hit("no_patches", patches.is_empty());
            seen.hit(
                "one_per_chunk",
                patches.len() > 1 && max_frames >= patches.len(),
            );
            seen.hit(
                "short_last_chunk",
                chunks.len() > 1
                    && rust::items(&chunks[0][1]).len()
                        > rust::items(&chunks[chunks.len() - 1][1]).len(),
            );
            seen.hit(
                "fewer_chunks_than_allowed",
                !chunks.is_empty() && chunks.len() < max_frames && patches.len() > max_frames,
            );
            Ok(())
        },
    );
    seen.require(&[
        "no_patches",
        "one_per_chunk",
        "short_last_chunk",
        "fewer_chunks_than_allowed",
    ]);
}

#[test]
#[ignore = "needs the Lean oracle; run with --ignored"]
fn test_frames_agrees_with_the_model() {
    let seen = Coverage::default();
    agree(
        Op::Frames,
        &witnesses::frames(),
        arb_frames_input(),
        |input, output| {
            let frames = rust::items(output);
            let kinds: Vec<_> = frames.iter().map(|f| f[0].as_str()).collect();
            prop_assert_eq!(kinds.first(), Some(&Some("skeleton")));
            prop_assert_eq!(kinds.last(), Some(&Some("complete")));
            let patches = &frames[1..frames.len() - 1];
            prop_assert!(patches.iter().all(|f| f[0] == "patch"));
            prop_assert!(patches.len() <= rust::number(&input["max_frames"]));
            let table = rust::items(&input["table"]);
            let mut previous = usize::MAX;
            for frame in patches {
                let members = rust::items(&frame[2]);
                prop_assert!(!members.is_empty(), "an empty patch frame");
                let mut highest = 0;
                for member in members {
                    let path = rust::path(&member[0]);
                    check_path_lengths(std::slice::from_ref(&path), DEPTH_CAP)?;
                    let entry = table.iter().find(|entry| entry[0] == member[0]);
                    highest = highest.max(rust::number(&entry.expect("a planned path")[1]));
                }
                let rank = rust::number(&frame[1]);
                prop_assert_eq!(rank, highest, "frame priority");
                prop_assert!(rank <= previous, "patch frame priorities increase");
                previous = rank;
            }
            seen.hit("no_patch_frame", patches.is_empty());
            seen.hit("several_patch_frames", patches.len() > 1);
            seen.hit(
                "frame_above_the_skeleton",
                patches.iter().any(|f| rust::number(&f[1]) > 100),
            );
            Ok(())
        },
    );
    seen.require(&[
        "no_patch_frame",
        "several_patch_frames",
        "frame_above_the_skeleton",
    ]);
}
