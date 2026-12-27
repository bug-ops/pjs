---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[078-ci-pipeline/spec|spec]]"
---

# Delta: pinned-toolchains-node26-gate

Merged into [[078-ci-pipeline/spec|spec]] on 2026-12-27 (#1012, #1011, #978, #981, #1017).

## MODIFIED
- FR-012: default toolchain 1.101.0; `setup-rust` installs from a digest-pinned channel manifest instead of wrapping `dtolnay/rust-toolchain`; nightly `nightly-2026-12-24`.
- FR-015: `msrv` checks 1.100.0 (`pjson-rs`) and 1.89.0.
- FR-007: Node 26 added to the JS client matrix.
- FR-018: all `gungraun_*` targets are gated, and every benchmark of the base must be compared.

## ADDED
- FR-015: report-only `semver` job.
