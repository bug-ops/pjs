//! Generators shared by the harness acceptance tests.

use pjson_rs_domain::{JsonPath, PathSegment};
use proptest::prelude::*;

/// Keys that exercise quoting, escaping, ordering and non-BMP text.
pub const SPECIAL_KEYS: &[&str] = &[
    "", ".", "a.b", "[", "]", "\"", "\\", "/", "$", "\n", "\r\t", "\u{0}", "\u{1f}", "\u{7f}",
    "\u{2028}", "é", "\u{ffff}", "😀", "id", "ID", "0",
    // Escapes are written only inside non-plain keys.
    ".\u{8}", ".\u{c}", ".\t", "[\n", "]\r", ".\u{0}", ".\u{b}", "[\u{1f}", ".\"", "]\\",
];

/// A special or arbitrary object key.
pub fn arb_key() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(SPECIAL_KEYS).prop_map(str::to_owned),
        any::<String>(),
    ]
}

/// A path of up to seven segments.
pub fn arb_path() -> impl Strategy<Value = JsonPath> {
    let index = prop_oneof![
        prop::sample::select(&[0, 1, (1 << 53) + 1, usize::MAX][..]),
        any::<usize>(),
    ];
    let segment = prop_oneof![
        arb_key().prop_map(PathSegment::Key),
        index.prop_map(PathSegment::Index),
    ];
    prop::collection::vec(segment, 0..8).prop_map(JsonPath::from_segments)
}
