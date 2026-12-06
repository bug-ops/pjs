//! `BufferPool::acquire` plus drop and `AlignedBuffer` benchmarks (#774, #790)
//!
//! Hit: a warmed pool hands the same buffer back on every iteration.
//! Miss: a fresh pool allocates (and the drop returns the buffer to the pool).
//! `aligned_buffer`: allocate/free, `extend_from_slice` fill and `reserve` growth,
//! 1 KiB to 1 MiB.

#![expect(clippy::expect_used, reason = "benchmark harness")]

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use pjson_rs::parser::{
    BufferPool, BufferSize,
    buffer_pool::{AlignedBuffer, SimdType},
};
use std::hint::black_box;

const CLASSES: [BufferSize; 3] = [BufferSize::Small, BufferSize::Medium, BufferSize::Large];
const ALIGNMENT: SimdType = SimdType::Avx2;
const CHUNK: [u8; 64] = [0xA5; 64];
const SIZES: [usize; 4] = [1 << 10, 16 << 10, 256 << 10, 1 << 20];

fn bench_acquire_drop(c: &mut Criterion) {
    let mut group = c.benchmark_group("buffer_pool_acquire_drop");

    for size in CLASSES {
        let id = format!("{size:?}");

        let pool = BufferPool::new();
        drop(pool.acquire(size).expect("warm-up acquire succeeds"));
        group.bench_with_input(BenchmarkId::new("hit", &id), &size, |b, &size| {
            b.iter(|| drop(black_box(pool.acquire(size).expect("acquire succeeds"))));
        });

        group.bench_with_input(BenchmarkId::new("miss", &id), &size, |b, &size| {
            b.iter_batched(
                BufferPool::new,
                |pool| drop(black_box(pool.acquire(size).expect("acquire succeeds"))),
                BatchSize::PerIteration,
            );
        });
    }

    group.finish();
}

fn bench_aligned_buffer(c: &mut Criterion) {
    let mut group = c.benchmark_group("aligned_buffer");

    for size in SIZES {
        group.bench_with_input(BenchmarkId::new("alloc_free", size), &size, |b, &size| {
            b.iter(|| {
                drop(black_box(
                    AlignedBuffer::new(size, ALIGNMENT.into()).expect("alloc"),
                ))
            });
        });

        group.bench_with_input(BenchmarkId::new("extend_fill", size), &size, |b, &size| {
            let mut buffer = AlignedBuffer::new(size, ALIGNMENT.into()).expect("alloc");
            b.iter(|| {
                buffer.clear();
                for _ in 0..size / CHUNK.len() {
                    buffer.extend_from_slice(&CHUNK).expect("fits");
                }
                black_box(buffer.len())
            });
        });

        group.bench_with_input(BenchmarkId::new("reserve_grow", size), &size, |b, &size| {
            b.iter_batched(
                || AlignedBuffer::new(CHUNK.len(), ALIGNMENT.into()).expect("alloc"),
                |mut buffer| {
                    let mut target = CHUNK.len();
                    while target < size {
                        target *= 2;
                        buffer.reserve(target).expect("grows");
                    }
                    black_box(buffer.capacity())
                },
                BatchSize::PerIteration,
            );
        });
    }

    group.finish();
}

criterion_group!(benches, bench_acquire_drop, bench_aligned_buffer);
criterion_main!(benches);
