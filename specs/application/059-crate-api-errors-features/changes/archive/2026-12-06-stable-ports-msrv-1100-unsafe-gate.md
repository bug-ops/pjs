---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[059-crate-api-errors-features/spec|spec]]"
  - "[[052-domain-gat-ports/spec|052]]"
  - "[[078-ci-pipeline/spec|078]]"
  - "[[constitution]]"
---

# Delta: stable-ports-msrv-1100-unsafe-gate

Issues #806, #807, #809, #795. Constitution sections I, II and III were amended with it (approved by the maintainer). Merged into [[059-crate-api-errors-features/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-001 Crate-level attributes: the crate no longer enables `#![feature(impl_trait_in_assoc_type)]` or `feature(once_cell_try)`; it builds without nightly features. It adds `#![deny(unsafe_code)]` (a module that needs `unsafe` opts in with `#[expect(unsafe_code, reason = "...")]`; `parser::buffer_pool` is the first) next to `#![warn(rust_2018_idioms)]`, `#![warn(missing_docs)]` and `#![deny(unsafe_op_in_unsafe_fn)]`. A workspace `[workspace.lints]` table sets `allow_attributes` and `allow_attributes_without_reason` to deny and `unwrap_used`, `expect_used`, `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block` to warn; `#[allow(...)]` is replaced by `#[expect(..., reason = "...")]`; `clippy.toml` allows `unwrap` and `expect` in tests; `.cargo/config.toml` sets `build.warnings = "deny"`. `rust-toolchain.toml` keeps the dated nightly pin for tooling (078 FR-012).
- FR-003 Root re-exports: items of removed ports and services (orchestrator types, metrics collector types, writer types) are dropped from `lib.rs`.
- FR-010 Package metadata: `rust-version = "1.100"` for `pjson-rs`; the package description no longer says it requires nightly. `pastey` is no longer a dependency.
- Feature `metrics` (FR-008 table): no longer enables a nightly feature gate.

## REMOVED
- Open Questions: "`rust-version = 1.89` is unenforceable with nightly-only features (#608)" (the `msrv` job now also checks `cargo +1.100 check -p pjson-rs --all-features --all-targets --locked`); upstream stabilisation tracking in #580 (closed as superseded).
- Claim in the Verification callout that the crate is nightly-only for ports.

## Deviations
none.
