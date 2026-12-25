//! `compress -> wire text -> decompress` returns the original value for every strategy,
//! including payloads that look like the compressor's own markers.

use pjson_rs::compression::{CompressionStrategy, SchemaAnalyzer, SchemaCompressor};
use pjson_rs::domain::value_objects::Priority;
use pjson_rs::stream::StreamFrame;
use pjson_rs::stream::compression_integration::{StreamingCompressor, StreamingDecompressor};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

#[expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]
fn decode_wire(data: &Value, strategy: CompressionStrategy) -> Value {
    let mut compressor = StreamingCompressor::with_strategies(strategy.clone(), strategy);
    let frame = StreamFrame {
        data: data.clone(),
        priority: Priority::CRITICAL,
        metadata: HashMap::new(),
    };
    let mut compressed = compressor.compress_frame(frame).unwrap();
    let wire = serde_json::to_string(&compressed.compressed_data.data).unwrap();
    compressed.compressed_data.data = serde_json::from_str(&wire).unwrap();
    StreamingDecompressor::new()
        .decompress_frame(compressed)
        .unwrap()
        .data
}

fn collect_strings(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::String(s) => {
            out.insert(s.clone());
        }
        Value::Array(items) => items.iter().for_each(|v| collect_strings(v, out)),
        Value::Object(obj) => obj.values().for_each(|v| collect_strings(v, out)),
        _ => {}
    }
}

/// Every strategy, with a dictionary over every second string so both substituted and literal
/// strings occur, plus whatever the analyzer picks.
#[expect(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]
fn strategies_for(data: &Value) -> Vec<CompressionStrategy> {
    let mut strings = BTreeSet::new();
    collect_strings(data, &mut strings);
    let dictionary: HashMap<String, u16> = strings.into_iter().step_by(2).zip(0..).collect();
    vec![
        CompressionStrategy::None,
        CompressionStrategy::Delta,
        CompressionStrategy::RunLength,
        CompressionStrategy::Dictionary {
            dictionary: dictionary.clone(),
        },
        CompressionStrategy::Hybrid {
            string_dict: dictionary,
        },
        SchemaAnalyzer::new().analyze(data).unwrap(),
    ]
}

/// Compares serialized text so the sign of zero counts too.
fn assert_round_trips(data: &Value) {
    for strategy in strategies_for(data) {
        let decoded = decode_wire(data, strategy.clone());
        assert_eq!(decoded.to_string(), data.to_string(), "{strategy:?}");
    }
}

#[test]
fn run_marker_shaped_objects_round_trip() {
    assert_round_trips(&json!({"items": [1, 2, 3, {"rle_count": 5, "rle_value": "x"}]}));
}

#[test]
fn delta_header_shaped_arrays_round_trip() {
    assert_round_trips(&json!({"a": [{"delta_base": 100, "delta_type": "x"}, 1, 2]}));
}

#[test]
fn run_marker_with_large_count_stays_literal() {
    assert_round_trips(&json!([{"rle_value": 0, "rle_count": 100_000}]));
}

#[test]
fn partial_and_nested_marker_shapes_round_trip() {
    let header = json!({"delta_base": 1, "delta_type": "numeric_sequence"});
    for data in [
        json!([{"rle_value": 1}, {"rle_count": 2}]),
        json!([[{"rle_value": "x", "rle_count": 3}], 1, 2]),
        json!({"rle_value": [header, 1], "rle_count": {"delta_base": [header]}}),
        json!([header, header, header, header]),
        json!([{"\u{7F}rle_value": 1, "rle_value": 2, "\u{7F}": 3, "\u{7F}\u{7F}delta_base": 4}]),
        json!([{"\u{7F}rle_count": "\u{7F}0"}, "\u{7F}", "\u{7F}\u{7F}0"]),
        json!(vec![
            json!({"rle_value": "premium_subscription_tier", "rle_count": 9});
            20
        ]),
    ] {
        assert_round_trips(&data);
    }
}

#[test]
fn repeated_nested_objects_beyond_the_decoder_budget_round_trip() {
    let nested = (0..20).fold(json!(1), |inner, _| json!({ "a": inner }));
    assert_round_trips(&vec![nested; 800].into());
}

#[test]
fn repeated_small_objects_beyond_the_decoder_budget_round_trip() {
    assert_round_trips(&vec![json!({"a": 1}); 15_000].into());
}

#[test]
fn repeated_enum_strings_beyond_the_decoder_budget_round_trip() {
    let states = [
        "subscription_state_is_active",
        "subscription_state_is_paused",
    ];
    let data: Vec<&str> = states.into_iter().cycle().take(180_000).collect();
    assert_round_trips(&data.into());
}

#[test]
fn long_runs_beyond_the_decoder_budget_still_shrink() {
    let data = Value::from(vec![0; 400_000]);
    assert_round_trips(&data);
    let compressed = SchemaCompressor::with_strategy(CompressionStrategy::RunLength)
        .compress(&data)
        .unwrap();
    assert!(compressed.compressed_size < data.to_string().len() / 2);
}

#[test]
fn fixed_dictionary_with_unresolvable_indices_round_trips() {
    let data = json!(["aaaa", "bbbb", "\u{7F}cccc"]);
    for indices in [[0, 0, 1], [5, 6, 7], [1, 3, 0]] {
        let dictionary: HashMap<String, u16> = ["aaaa", "bbbb", "\u{7F}cccc"]
            .into_iter()
            .map(String::from)
            .zip(indices)
            .collect();
        for strategy in [
            CompressionStrategy::Dictionary {
                dictionary: dictionary.clone(),
            },
            CompressionStrategy::Hybrid {
                string_dict: dictionary.clone(),
            },
        ] {
            assert_eq!(decode_wire(&data, strategy.clone()), data, "{strategy:?}");
        }
    }
}

/// `inner` inside `levels` single-element arrays.
fn nest(inner: Value, levels: usize) -> Value {
    (0..levels).fold(inner, |value, _| json!([value]))
}

/// Payloads whose markers would add a nesting level, each `depth` containers deep.
fn marker_candidates(depth: usize) -> [Value; 3] {
    let strings = json!(vec!["premium_subscription_tier"; 40]);
    let arrays = json!(vec![[1_000_000_000_000u64; 4]; 40]);
    let integers: Value = (1_000_000_000_000..1_000_000_000_040u64)
        .collect::<Vec<_>>()
        .into();
    [
        nest(strings, depth - 1),
        nest(arrays, depth - 2),
        nest(integers, depth - 1),
    ]
}

/// `serde_json` parses at most 127 nested containers by default.
#[test]
fn payloads_at_the_parser_depth_limit_round_trip() {
    for depth in 124..=127 {
        for data in marker_candidates(depth) {
            serde_json::from_str::<Value>(&data.to_string()).unwrap();
            assert_round_trips(&data);
        }
    }
}

#[test]
fn markers_are_still_emitted_below_the_parser_depth_limit() {
    // At depth 126 each marker lands exactly on the limit.
    let [strings, arrays, integers] = marker_candidates(126);
    for (data, strategy) in [
        (strings, CompressionStrategy::RunLength),
        (arrays, CompressionStrategy::RunLength),
        (integers, CompressionStrategy::Delta),
    ] {
        let compressed = SchemaCompressor::with_strategy(strategy)
            .compress(&data)
            .unwrap();
        assert!(compressed.compressed_size < data.to_string().len());
    }
}

fn arb_text() -> impl Strategy<Value = String> {
    let reserved = || {
        prop::sample::select(vec![
            "rle_value",
            "rle_count",
            "delta_base",
            "delta_type",
            "numeric_sequence",
            "",
        ])
    };
    prop_oneof![
        4 => reserved().prop_map(String::from),
        2 => (1..3usize, reserved()).prop_map(|(n, s)| "\u{7F}".repeat(n) + s),
        1 => "\u{7F}{0,2}[0-9]",
        1 => Just("premium_subscription_tier".to_string()),
        2 => "[a-c]{0,3}",
    ]
}

fn arb_leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        (-3..3i64).prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        prop::sample::select(vec![0.0, -0.0, 1.5, 100.0]).prop_map(Value::from),
        arb_text().prop_map(Value::from),
    ]
}

/// Integer arrays long and large enough for delta encoding to pay off.
fn arb_sequence() -> impl Strategy<Value = Value> {
    (1_000_000_000_000..1_000_000_001_000u64, 3..20u64)
        .prop_map(|(base, len)| (base..base + len).collect::<Vec<_>>().into())
}

fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![4 => arb_leaf(), 1 => arb_sequence()];
    leaf.prop_recursive(4, 64, 6, |inner| {
        let items = prop::collection::vec(inner.clone(), 0..5);
        prop_oneof![
            items.clone().prop_map(Value::from),
            prop::collection::btree_map(arb_text(), inner.clone(), 0..4)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
            // Runs long enough for run-length encoding to pay off.
            prop::collection::vec((inner.clone(), 1..30usize), 1..4).prop_map(|runs| {
                runs.into_iter()
                    .flat_map(|(value, count)| std::iter::repeat_n(value, count))
                    .collect::<Vec<_>>()
                    .into()
            }),
            (inner.clone(), prop::sample::select(vec![0u64, 3, 100_000]))
                .prop_map(|(value, count)| json!({"rle_value": value, "rle_count": count})),
            (inner, items).prop_map(|(base, items)| {
                let header = json!({"delta_base": base, "delta_type": "numeric_sequence"});
                std::iter::once(header)
                    .chain(items)
                    .collect::<Vec<_>>()
                    .into()
            }),
        ]
    })
}

proptest! {
    #[test]
    fn every_strategy_round_trips_arbitrary_json(data in arb_json()) {
        assert_round_trips(&data);
    }
}
