//! Acceptance tests for the tagged codec and the path codec (spec 082, plan sections 3 and 12).

mod common;

use common::{arb_key, arb_path};
use pjs_formal_tests::{decode, encode, path_from_json, path_to_json};
use pjson_rs_domain::{JsonData, JsonPath};
use proptest::prelude::*;
use serde_json::{Value, json};

/// Finite doubles only, both zeros included.
fn arb_finite_f64() -> impl Strategy<Value = f64> {
    use prop::num::f64::{NEGATIVE, NORMAL, POSITIVE, SUBNORMAL, ZERO};
    prop_oneof![
        prop::sample::select(&[0.0, -0.0, 1.0, 1e300, -1e-300, f64::MAX, f64::MIN_POSITIVE][..]),
        POSITIVE | NEGATIVE | NORMAL | SUBNORMAL | ZERO,
    ]
}

fn arb_scalar() -> impl Strategy<Value = JsonData> {
    prop_oneof![
        Just(JsonData::Null),
        any::<bool>().prop_map(JsonData::from),
        prop::sample::select(&[0, -1, i64::MIN, i64::MAX][..]).prop_map(JsonData::from),
        any::<i64>().prop_map(JsonData::from),
        prop::sample::select(&[i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX][..])
            .prop_map(JsonData::from),
        any::<u64>().prop_map(JsonData::from),
        arb_finite_f64().prop_filter_map("finite float", |f| JsonData::float(f).ok()),
        arb_key().prop_map(JsonData::from),
    ]
}

fn arb_json_data() -> impl Strategy<Value = JsonData> {
    arb_scalar().prop_recursive(8, 64, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(JsonData::Array),
            prop::collection::hash_map(arb_key(), inner, 0..6).prop_map(JsonData::Object),
        ]
    })
}

/// Protocol equality: `PartialEq` on `JsonData` treats `-0.0` and `0.0` as equal.
fn same(a: &JsonData, b: &JsonData) -> bool {
    match (a, b) {
        (JsonData::Float(x), JsonData::Float(y)) => x.get().to_bits() == y.get().to_bits(),
        (JsonData::Array(x), JsonData::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (JsonData::Object(x), JsonData::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, a)| y.get(k).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

/// `JsonData -> Value -> tagged -> wire text -> tagged -> JsonData`.
#[expect(
    clippy::expect_used,
    reason = "test helpers fail the test by panicking"
)]
fn round_trip(data: &JsonData) -> JsonData {
    let value = serde_json::to_value(data).expect("finite data converts to Value");
    let wire = encode(&value).to_string();
    let tagged: Value = serde_json::from_str(&wire).expect("the tagged form is JSON");
    decode(&tagged).expect("an encoded value decodes")
}

/// Tagged-looking and plain JSON, mostly malformed.
fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        prop::sample::select(
            &[
                "null", "bool", "num", "str", "arr", "obj", "NaN", "1", "-0.0", "1e999", "x"
            ][..]
        )
        .prop_map(Value::from),
    ];
    leaf.prop_recursive(5, 48, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map(".{0,3}", inner, 0..3)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn test_decode_conversion_round_trip_is_identity(data in arb_json_data()) {
        let back = round_trip(&data);
        prop_assert!(same(&data, &back), "{:?} became {:?}", data, back);
    }

    #[test]
    fn test_decode_arbitrary_json_never_panics(json in arb_json()) {
        let _ = decode(&json);
        let _ = path_from_json(&json);
    }

    #[test]
    fn test_path_from_json_inverts_path_to_json(path in arb_path()) {
        prop_assert_eq!(path_from_json(&path_to_json(&path)).ok(), Some(path));
    }
}

#[test]
fn test_decode_round_trip_keeps_number_kind_and_sign() {
    for data in [
        JsonData::float(-0.0).unwrap(),
        JsonData::float(0.0).unwrap(),
        JsonData::float(1.0).unwrap(),
        JsonData::Integer(1),
        JsonData::from(i64::MIN),
        JsonData::from(i64::MAX),
        JsonData::from(i64::MAX as u64 + 1),
        JsonData::from(u64::MAX),
    ] {
        let back = round_trip(&data);
        assert!(same(&data, &back), "{data:?} became {back:?}");
    }
}

#[test]
fn test_encode_wire_format() {
    let value = json!({"b": [true, "s", -0.0, 1e300, u64::MAX, i64::MIN], "a": null, "B": {}});
    assert_eq!(
        encode(&value),
        json!([
            "obj",
            [
                ["B", ["obj", []]],
                ["a", ["null"]],
                [
                    "b",
                    [
                        "arr",
                        [
                            ["bool", true],
                            ["str", "s"],
                            ["num", "-0.0"],
                            ["num", "1e+300"],
                            ["num", "18446744073709551615"],
                            ["num", "-9223372036854775808"],
                        ]
                    ]
                ],
            ]
        ])
    );
}

#[test]
fn test_decode_malformed_input_is_an_error() {
    for tagged in [
        json!(null),
        json!([]),
        json!({}),
        json!(["nope"]),
        json!(["null", 1]),
        json!(["bool"]),
        json!(["bool", "true"]),
        json!(["num", 1]),
        json!(["num", ""]),
        json!(["num", "abc"]),
        json!(["num", "NaN"]),
        json!(["num", "inf"]),
        json!(["num", "1e999"]),
        json!(["str", 1]),
        json!(["arr", [1]]),
        json!(["obj", [["k"]]]),
        json!(["obj", [[1, ["null"]]]]),
    ] {
        assert!(decode(&tagged).is_err(), "accepted {tagged}");
    }
}

#[test]
fn test_decode_non_canonical_number_token_is_an_error() {
    for token in [
        "-0",
        "+1",
        "01",
        "00",
        "-01",
        "1.50",
        "0.00",
        "00.5",
        "+1.0",
        "1.",
        ".5",
        "1E2",
        "1e2",
        "1e300",
        "1E+300",
        "1e+0300",
        "1e-999",
        "100000000000000000000.0",
        "0.1e1",
    ] {
        let tagged = json!(["num", token]);
        assert!(decode(&tagged).is_err(), "accepted {tagged}");
    }
}

#[test]
fn test_decode_unsorted_or_repeated_keys_are_an_error() {
    let v = json!(["null"]);
    for tagged in [
        json!(["obj", [["b", v], ["a", v]]]),
        json!(["obj", [["a", v], ["B", v]]]),
        json!(["obj", [["a", v], ["a", v]]]),
        json!(["obj", [["a", v], ["b", v], ["a", v]]]),
        json!(["arr", [["obj", [["b", v], ["a", v]]]]]),
        json!(["obj", [["a", ["obj", [["b", v], ["a", v]]]]]]),
        json!(["arr", [["num", "01"]]]),
        json!(["obj", [["a", ["num", "1.50"]]]]),
    ] {
        assert!(decode(&tagged).is_err(), "accepted {tagged}");
    }
}

#[test]
fn test_path_to_json_segment_shapes() {
    let path = JsonPath::root()
        .append_key("a.b")
        .append_index(usize::MAX)
        .append_key("0");
    assert_eq!(path_to_json(&path), json!(["a.b", usize::MAX, "0"]));
    assert_eq!(path_to_json(&JsonPath::root()), json!([]));
}

#[test]
fn test_path_from_json_malformed_input_is_an_error() {
    for input in [
        json!(null),
        json!("$"),
        json!([-1]),
        json!([1.5]),
        json!([null]),
        json!([[0]]),
    ] {
        assert!(path_from_json(&input).is_err(), "accepted {input}");
    }
}
