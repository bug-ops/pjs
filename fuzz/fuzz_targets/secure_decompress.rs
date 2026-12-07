#![no_main]

use libfuzzer_sys::fuzz_target;
use pjs_fuzz::assert_decode_error;
use pjson_rs::compression::secure::{ByteCodec, SecureCompressedData, SecureCompressor};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, payload)) = data.split_first() else {
        return;
    };
    let codec = match selector % 4 {
        0 => ByteCodec::None,
        1 => ByteCodec::Deflate,
        2 => ByteCodec::Gzip,
        _ => ByteCodec::Brotli,
    };
    let compressed =
        SecureCompressedData::from_compressed(codec.clone(), payload.to_vec(), payload.len());
    let compressor = SecureCompressor::with_default_security(codec);
    assert_decode_error(compressor.decompress_protected(&compressed));
    assert_decode_error(compressor.decompress_nested(&compressed, usize::from(selector >> 2)));
});
