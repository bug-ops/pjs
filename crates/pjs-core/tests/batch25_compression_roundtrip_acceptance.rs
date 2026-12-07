//! Acceptance test for #895: whatever `compress` returns, the same compressor
//! decompresses; input above the ratio limit is refused at `compress`.

#![cfg(feature = "compression")]

use pjson_rs::{ByteCodec, compression::secure::SecureCompressor};

#[test]
fn test_compress_highly_repetitive_input_is_refused_with_a_ratio_error() {
    let data = vec![b'a'; 1024 * 1024];
    for codec in [ByteCodec::Deflate, ByteCodec::Gzip, ByteCodec::Brotli] {
        let compressor = SecureCompressor::with_default_security(codec.clone());

        let refused = compressor.compress(&data).err().map(|e| e.to_string());

        assert!(
            refused
                .as_deref()
                .is_some_and(|e| e.to_lowercase().contains("ratio")),
            "{codec:?}: {refused:?}"
        );
    }
}
