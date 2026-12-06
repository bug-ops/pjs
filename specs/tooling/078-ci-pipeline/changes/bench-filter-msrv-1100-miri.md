---
tags:
  - sdd
  - delta
created: 2026-12-06
status: open
related:
  - "[[078-ci-pipeline/spec|spec]]"
  - "[[059-crate-api-errors-features/spec|059]]"
  - "[[040-buffer-pool-aligned-alloc/spec|040]]"
---

# Delta: bench-filter-msrv-1100-miri

Issues #779, #806, #795. FR-018 (instruction-count job) is unchanged because #777 is not part of this batch. Open until the batch PR merges.

## MODIFIED
- FR-002: the `rust` filter also covers `crates/pjs-bench/**`.
- FR-015: job `msrv` shall additionally run `cargo +1.100 check -p pjson-rs --all-features --all-targets --locked`; `rust-version` is 1.100 on `pjson-rs` and 1.89 on `pjson-rs-domain` and `pjs-wasm`. The sentence "`pjson-rs` carries none (#608)" is replaced accordingly.
- FR-016: the Miri run uses the filter `parser::buffer_pool` only (`parser::aligned_alloc` is deleted, see 040).
- FR-012 compile flags: `.cargo/config.toml` sets `build.warnings = "deny"`; jobs that reset `RUSTFLAGS` (coverage, gungraun, bench, fuzz) set `CARGO_BUILD_WARNINGS=warn` only where the job is meant to tolerate warnings.
- FR-012 toolchain: unchanged (dated nightly pin stays for tooling; moving the default to stable is a separate follow-up).

## Deviations
none yet.
