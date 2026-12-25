//! Domain patch extraction benchmarks (#755, #756)
//!
//! Measures the two halves of `Stream::create_patch_frames` on a wide document:
//! the priority-priced traversal (`extract_prioritized_patches`) and the
//! chunking commit (`commit_patch_frames`).

#![expect(clippy::expect_used, reason = "benchmark harness")]

use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use pjson_rs_domain::Stream;
use pjson_rs_domain::entities::stream::StreamConfig;
use pjson_rs_domain::value_objects::{JsonData, Priority, SessionId};
use serde_json::{Map, Value, json};
use std::hint::black_box;
use std::num::NonZeroUsize;

const LEAVES: usize = 10_000;
const MAX_FRAMES: NonZeroUsize = NonZeroUsize::new(100).expect("non-zero");

/// Leading key bytes of the wide document; the longer ones are shared by every key.
const SHORT_PREFIX: &str = "field_";
const LONG_PREFIX: &str = "customer_address_line_";
const URL_PREFIX: &str = "https://example.com/api/v1/resources/";

fn wide_stream(key_prefix: &str) -> Stream {
    let source: Map<String, Value> = (0..LEAVES)
        .map(|i| (format!("{key_prefix}{i}"), json!(i)))
        .collect();
    let mut stream = Stream::new(
        SessionId::new(),
        JsonData::from(Value::Object(source)),
        StreamConfig::default(),
    );
    stream
        .start_streaming()
        .expect("a new stream starts streaming");
    stream
}

fn bench_extract(c: &mut Criterion) {
    let mut group = c.benchmark_group("patch_extraction");
    group.throughput(Throughput::Elements(LEAVES as u64));

    for (name, key_prefix) in [
        ("extract_prioritized_patches", SHORT_PREFIX),
        ("extract_prioritized_patches_long_prefix", LONG_PREFIX),
        ("extract_prioritized_patches_url_prefix", URL_PREFIX),
    ] {
        let stream = wide_stream(key_prefix);
        group.bench_function(name, |b| {
            b.iter(|| {
                stream
                    .extract_prioritized_patches(black_box(Priority::BACKGROUND))
                    .expect("extraction succeeds")
            });
        });
    }

    group.bench_function("commit_patch_frames", |b| {
        b.iter_batched(
            || {
                let stream = wide_stream(SHORT_PREFIX);
                let patches = stream
                    .extract_prioritized_patches(Priority::BACKGROUND)
                    .expect("extraction succeeds");
                (stream, patches)
            },
            |(mut stream, patches)| {
                stream
                    .commit_patch_frames(black_box(patches), MAX_FRAMES)
                    .expect("commit succeeds")
            },
            BatchSize::LargeInput,
        );
    });

    group.finish();
}

criterion_group!(benches, bench_extract);
criterion_main!(benches);
