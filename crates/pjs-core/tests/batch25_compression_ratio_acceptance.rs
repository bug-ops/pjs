//! Acceptance test for #896: a ratio limit that disables the check cannot be built.

use pjson_rs::CompressionRatio;

#[test]
fn test_compression_ratio_rejects_non_finite_and_below_one_also_when_deserialized() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.5, -1.0] {
        assert!(CompressionRatio::new(value).is_err(), "{value}");
    }
    assert!(CompressionRatio::new(1.0).is_ok());
    assert!(serde_json::from_str::<CompressionRatio>("0.5").is_err());
    assert!(serde_json::from_str::<CompressionRatio>("20.0").is_ok());
}
