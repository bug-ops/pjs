//! Acceptance test for #853: `compress` bounds its input by `max_decompressed_size`,
//! not by the compressed-side limit.

use pjson_rs::security::{CompressionBombDetector, compression_bomb::CompressionBombConfig};
use pjson_rs::{ByteCodec, compression::secure::SecureCompressor};

fn compressor() -> SecureCompressor {
    let config = CompressionBombConfig {
        max_compressed_size: 64,
        max_decompressed_size: 1024,
        ..CompressionBombConfig::default()
    };
    SecureCompressor::new(CompressionBombDetector::new(config), ByteCodec::None)
}

#[test]
fn test_compress_input_between_the_two_limits_succeeds() {
    assert!(compressor().compress(&[0_u8; 512]).is_ok());
}
