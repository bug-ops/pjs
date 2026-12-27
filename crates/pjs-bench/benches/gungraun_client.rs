//! Instruction-count benchmarks of the client patch application (ADR-002, #981).
//!
//! Counterpart of `client_apply_patches`: the entry point it drives exists only
//! under `--cfg pjs_bench`, and Valgrind runs on Linux only, so other builds
//! compile an empty `main`.

#[cfg(all(target_os = "linux", pjs_bench))]
#[path = "common/patches.rs"]
mod patches;

#[cfg(all(target_os = "linux", pjs_bench))]
#[expect(clippy::expect_used, reason = "benchmark harness")]
mod linux {
    use gungraun::{library_benchmark, library_benchmark_group};
    use pjson_rs::infrastructure::websocket::{WirePatch, fuzzing::ClientPatchHarness};

    use super::patches::{append_str_chunks, append_values, merge_entries, set_keys};

    const COUNT: usize = 1_000;

    fn session(patches: Vec<WirePatch>) -> (ClientPatchHarness, Vec<WirePatch>) {
        (ClientPatchHarness::new(), patches)
    }

    // The session is returned, so that dropping it is not measured.
    #[library_benchmark]
    #[bench::set_keys(session(set_keys(COUNT)))]
    #[bench::merge_entries(session(merge_entries(COUNT)))]
    #[bench::append_values(session(append_values(COUNT)))]
    #[bench::append_str_chunks(session(append_str_chunks(COUNT)))]
    fn client_patching(
        (mut harness, patches): (ClientPatchHarness, Vec<WirePatch>),
    ) -> ClientPatchHarness {
        harness
            .apply_patches(patches, usize::MAX)
            .expect("patches apply");
        harness
    }

    library_benchmark_group!(name = client, benchmarks = [client_patching]);
}

#[cfg(all(target_os = "linux", pjs_bench))]
use linux::client;

#[cfg(all(target_os = "linux", pjs_bench))]
gungraun::main!(library_benchmark_groups = client);

#[cfg(not(all(target_os = "linux", pjs_bench)))]
fn main() {}
