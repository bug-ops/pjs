//! Benchmark for `ClientStreamSession::apply_patches` (#670).
//!
//! The fuzzing entry point it drives exists only under `--cfg pjs_bench`:
//!
//! ```text
//! RUSTFLAGS="-C target-cpu=native --cfg pjs_bench" cargo bench -p pjs-bench --bench client_apply_patches
//! ```
//!
//! Each case applies one frame worth of patches to a fresh session:
//! `set_keys` (one `Set` per top-level key), `merge_entries` (one root `Merge`),
//! `append_values` (one `Append` of scalars) and `append_str_chunks`; the
//! `client_apply_frame` group merges one merge-framing payload (#701).

#[cfg(pjs_bench)]
#[path = "common/patches.rs"]
mod patches;

#[cfg(pjs_bench)]
#[expect(clippy::expect_used, reason = "benchmark harness")]
mod bench {
    use std::hint::black_box;

    use super::patches::{append_str_chunks, append_values, entry, merge_entries, set_keys};

    use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group};
    use pjson_rs::infrastructure::websocket::{WirePatch, fuzzing::ClientPatchHarness};
    use serde_json::Value;

    const COUNTS: [usize; 3] = [100, 1_000, 10_000];
    const MAX_BYTES: usize = usize::MAX;

    fn merge_frame(c: &mut Criterion) {
        let mut group = c.benchmark_group("client_apply_frame");
        for count in COUNTS {
            let payload = Value::Object((0..count).map(entry).collect());
            group.throughput(Throughput::Elements(count as u64));
            group.bench_with_input(
                BenchmarkId::new("merge_entries", count),
                &payload,
                |b, payload| {
                    b.iter_batched(
                        || (ClientPatchHarness::new(), payload.clone()),
                        |(mut harness, payload)| {
                            harness
                                .apply_frame(payload, MAX_BYTES)
                                .expect("frame applies");
                            black_box(harness.tracked_bytes())
                        },
                        BatchSize::LargeInput,
                    );
                },
            );
        }
        group.finish();
    }

    fn apply_patches(c: &mut Criterion) {
        type Build = fn(usize) -> Vec<WirePatch>;
        let cases: [(&str, Build); 4] = [
            ("set_keys", set_keys),
            ("merge_entries", merge_entries),
            ("append_values", append_values),
            ("append_str_chunks", append_str_chunks),
        ];
        let mut group = c.benchmark_group("client_apply_patches");
        for (name, build) in cases {
            for count in COUNTS {
                let patches = build(count);
                group.throughput(Throughput::Elements(count as u64));
                group.bench_with_input(BenchmarkId::new(name, count), &patches, |b, patches| {
                    b.iter_batched(
                        || (ClientPatchHarness::new(), patches.clone()),
                        |(mut harness, patches)| {
                            harness
                                .apply_patches(patches, MAX_BYTES)
                                .expect("patches apply");
                            black_box(harness.tracked_bytes())
                        },
                        BatchSize::LargeInput,
                    );
                });
            }
        }
        group.finish();
    }

    criterion_group!(benches, apply_patches, merge_frame);
}

#[cfg(pjs_bench)]
criterion::criterion_main!(bench::benches);

#[cfg(not(pjs_bench))]
fn main() {
    if std::env::args().any(|arg| arg == "--list") {
        return;
    }
    println!(
        "client_apply_patches skipped: run RUSTFLAGS=\"-C target-cpu=native --cfg pjs_bench\" cargo bench -p pjs-bench --bench client_apply_patches"
    );
}
