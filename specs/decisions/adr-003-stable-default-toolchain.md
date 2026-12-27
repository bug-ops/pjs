---
aliases:
  - ADR-003
  - Stable default toolchain
tags:
  - sdd
  - adr
  - decision
  - toolchain
  - ci
  - pjs
created: 2026-12-06
status: accepted
issue: "#813"
code:
  - rust-toolchain.toml
  - .github/actions/setup-rust/action.yml
  - .github/workflows/ci.yml
  - .github/workflows/release.yml
related:
  - "[[078-ci-pipeline/spec|078 CI pipeline]]"
  - "[[079-release-pipeline/spec|079 Release pipeline]]"
  - "[[constitution]]"
  - "[[MOC-specs]]"
---

# ADR-003: Stable Rust as the default toolchain

## Status

Accepted by explicit maintainer decision. Implemented in the issue batch #807 (PR #819); the pin removal was first filed as a follow-up (#813) and was pulled into this batch.

## Context

`rust-toolchain.toml` pinned a dated nightly. After #806 `pjson-rs` has no `#![feature]` gate and builds on stable 1.100, so the nightly was needed only for tooling: `cargo +nightly fmt`, Miri and cargo-fuzz.

## Decision

- `rust-toolchain.toml` selects stable `1.100` (the `pjson-rs` MSRV) with `rustfmt`, `clippy` and the three host targets.
- Formatting is plain `cargo fmt`; the `+nightly` prefix is gone from local gates and CI.
- The `setup-rust` composite action reads the channel from `rust-toolchain.toml` and accepts an optional `toolchain` input.
- Nightly is used only by the `miri` and `fuzz` jobs, which install one dated nightly explicitly; its value is the single workflow-level `NIGHTLY_TOOLCHAIN` env entry in `ci.yml`.
- The `msrv` job ("MSRV (1.89)") gates only 1.89 (`pjson-rs-domain`, `pjs-wasm`); the `pjson-rs` MSRV 1.100 is the default toolchain and is covered by the ordinary jobs.

## Consequences

- Contributors and CI build with the same stable compiler; no dependence on a nightly that can regress or disappear.
- Two version bump points: `channel` in `rust-toolchain.toml` and `NIGHTLY_TOOLCHAIN` in `ci.yml`.

## Amendment 2026-12-27 (#1012, #978)

- The default toolchain is `1.101.0`, no longer the `pjson-rs` MSRV; the `msrv` job checks 1.100.0 for `pjson-rs` and 1.89.0 for the other two crates.
- `setup-rust` installs only toolchains whose channel manifest digest it pins, so each bump also adds a pin ([[078-ci-pipeline/spec]] FR-012).
- Constitution sections II and VIII are amended accordingly (see its Amendments).

## See Also

- [[078-ci-pipeline/spec|078 FR-012]]
- [[constitution]]
