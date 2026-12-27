//! `PriorityStreamer::analyze` benchmarks (#774)
//!
//! Wide: one object with many scalar leaves. Deep: a chain of nested objects.

#![expect(clippy::expect_used, reason = "benchmark harness")]

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use pjson_rs::PriorityStreamer;
use std::hint::black_box;

#[path = "common/documents.rs"]
mod documents;
use documents::{deep_document, wide_document};

const WIDE_LEAVES: usize = 10_000;
const DEEP_LEVELS: usize = 64;

fn bench_analyze(c: &mut Criterion) {
    let streamer = PriorityStreamer::new();
    let mut group = c.benchmark_group("priority_streamer_analyze");

    let wide = wide_document(WIDE_LEAVES);
    group.throughput(Throughput::Elements(WIDE_LEAVES as u64));
    group.bench_function("wide", |b| {
        b.iter(|| {
            streamer
                .analyze(black_box(&wide))
                .expect("analyze succeeds")
        });
    });

    let deep = deep_document(DEEP_LEVELS);
    group.throughput(Throughput::Elements(DEEP_LEVELS as u64));
    group.bench_function("deep", |b| {
        b.iter(|| {
            streamer
                .analyze(black_box(&deep))
                .expect("analyze succeeds")
        });
    });

    group.finish();
}

criterion_group!(benches, bench_analyze);
criterion_main!(benches);
