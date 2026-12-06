---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[078-ci-pipeline/spec|spec]]"
  - "[[079-release-pipeline/spec|079]]"
  - "[[decisions/adr-003-stable-default-toolchain|ADR-003]]"
---

# Delta: stable-default-toolchain

Issue #813, implemented in PR #819. Merged into [[078-ci-pipeline/spec|spec]] on 2026-12-06. Supersedes the "separate follow-up" note in the FR-012 line of [[078-ci-pipeline/changes/archive/2026-12-06-bench-filter-msrv-1100-miri|bench-filter-msrv-1100-miri]].

## MODIFIED
- FR-012: `rust-toolchain.toml` selects stable `1.100` instead of a dated nightly; plain `cargo fmt`; `setup-rust` reads the channel from the file and takes an optional `toolchain` input; the dated nightly is the workflow-level `NIGHTLY_TOOLCHAIN`, passed to `miri`, `fuzz` and `fuzz-explore`.
- FR-015: `feature-matrix` runs on the default stable toolchain; the `msrv` job ("MSRV (1.89)") drops the `cargo +1.100` step added by the earlier batch delta, because 1.100 is now the default toolchain covered by the ordinary jobs.
- FR-016: `miri` installs the workflow-level dated nightly through the `toolchain` input.
- Overview problem statement no longer calls the repository nightly-only.
- 079 FR-003: the `publish` job no longer installs nightly.

## Deviations
none.
