# PJS - Priority JSON Streaming Protocol

High-performance Rust library for priority-based JSON streaming. Streaming responses are serialized with `sonic-rs` (SIMD, runtime CPU dispatch); parsing does not use `sonic-rs`.

## Rust Toolchain

`pjson-rs` builds on stable Rust (MSRV 1.100); async ports use return-position `impl Trait` in traits, so no nightly feature is required. `pjson-rs-domain` and `pjs-wasm` declare MSRV 1.89. `rust-toolchain.toml` selects stable Rust 1.101.0 (formatting and CI); rustup selects it automatically. Only the Miri, fuzz and formal extraction jobs install a dated nightly.

```bash
rustc --version  # shows stable 1.101.0
```

## Build Commands

```bash
cargo build                                    # Debug build
cargo build --release                          # Release build with LTO
cargo nextest run --workspace --all-features   # Run tests
cargo clippy --workspace --all-targets --all-features -- -D warnings  # Lint (zero warnings)
cargo fmt --all --check                       # Format check
cargo test --workspace --doc --all-features    # Doctests
cargo bench -p pjs-bench                       # Benchmarks
RUSTFLAGS="-C target-cpu=native --cfg pjs_bench" cargo bench -p pjs-bench  # Full suite incl. client_apply_patches
```

## Clean Architecture

Three strict layers with unidirectional dependencies:

1. **Domain** (`crates/pjs-domain/` plus `crates/pjs-core/src/domain/`) - Pure business logic; `pjs-domain` holds entities and value objects and stays WASM-compatible, `pjs-core/src/domain/` re-exports it and adds aggregates, async ports and services
2. **Application** (`crates/pjs-core/src/application/`) - CQRS orchestration, no business logic
3. **Infrastructure** (`crates/pjs-core/src/infrastructure/`) - Port implementations (HTTP, WebSocket, in-memory adapters)

NEVER import from a higher layer (domain cannot import application/infrastructure).

## Module Structure

```
crates/
├── pjs-core/       # Core library (published as pjson-rs)
├── pjs-domain/     # Domain types and value objects
├── pjs-bench/      # Criterion benchmarks
├── pjs-demo/       # Interactive demo servers
├── pjs-wasm/       # WebAssembly bindings
├── pjs-js-client/  # JavaScript client
└── pjs-formal-tests/  # Differential tests against the Lean model
formal/             # Lean 4 reference model and proofs (see CONTRIBUTING.md, Formal Gates)
```

## Code Quality Standards

- Zero clippy warnings required
- All documentation in English
- Comments only for complex logic blocks
- No emoji in commits or documentation

## Coverage Requirements

Targets; CI reports coverage to Codecov as informational, so reviewers enforce them.

| Layer | Minimum |
|-------|---------|
| Security | 100% |
| Domain | 80% |
| Application | 70% |
| Infrastructure | 60% |

## Lints

CI builds with `RUSTFLAGS="-D warnings"` and clippy `-D warnings`; the workspace denies `unsafe_op_in_unsafe_fn` and `clippy::allow_attributes`. Never use `#[allow]`; use `#[expect(lint, reason = "...")]` on the narrowest item. `unwrap()`/`expect()` warn outside tests.

## Commit Format

Use Conventional Commits: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `style`, `build`, `ci`, `chore`, `release`. Scopes are crate or module names (`pjson-rs`, `pjson-rs-domain`, `wasm`, `parser`, `stream`, `http`, `security`, `bench`, `ci`). Mark breaking changes with `!` and a `BREAKING CHANGE:` footer.

NEVER mention co-authorship or AI generation.

## Allowed Licenses

The allow-list in `deny.toml`: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0, 0BSD, Zlib.
