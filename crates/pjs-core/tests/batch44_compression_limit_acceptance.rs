//! Acceptance tests for #853: `compress` bounds its input by `max_decompressed_size`
//! and its encoded output by `max_compressed_size`.

use pjson_rs::security::{CompressionBombDetector, compression_bomb::CompressionBombConfig};
use pjson_rs::{ByteCodec, compression::secure::SecureCompressor};

fn compressor(codec: ByteCodec) -> SecureCompressor {
    let config = CompressionBombConfig {
        max_compressed_size: 64,
        max_decompressed_size: 1024,
        ..CompressionBombConfig::default()
    };
    SecureCompressor::new(CompressionBombDetector::new(config), codec)
}

#[cfg(feature = "compression")]
#[test]
fn test_compress_input_above_compressed_limit_with_fitting_output_succeeds() {
    let compressor = compressor(ByteCodec::Gzip);

    let compressed = compressor.compress(&[0_u8; 512]).expect("output fits");

    assert!(compressed.data().len() <= 64);
    assert_eq!(
        compressor
            .decompress_protected(&compressed)
            .expect("round trip"),
        [0_u8; 512]
    );
}

#[test]
fn test_compress_output_above_compressed_limit_is_rejected() {
    assert!(compressor(ByteCodec::None).compress(&[0_u8; 65]).is_err());
}

#[test]
fn test_compress_output_at_compressed_limit_succeeds() {
    assert!(compressor(ByteCodec::None).compress(&[0_u8; 64]).is_ok());
}
