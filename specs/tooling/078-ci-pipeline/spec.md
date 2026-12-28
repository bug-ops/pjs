---
aliases:
  - CI pipeline
  - continuous integration
tags:
  - sdd
  - spec
  - ci
  - supply-chain
created: 2026-11-15
status: implemented
priority: P1
related:
  - "[[079-release-pipeline/spec]]"
  - "[[022-ci-js-client-enforcement/spec]]"
  - "[[072-wasm-packaging-targets/spec]]"
  - "[[076-fuzz-targets/spec]]"
  - "[[075-bench-suite/spec]]"
  - "[[077-demo-servers/spec]]"
code:
  - .github/workflows/ci.yml
  - .github/workflows/dependabot-automerge.yml
  - .github/workflows/labeler.yml
  - .github/workflows/formal.yml
  - .github/actions/formal-extract/action.yml
  - .github/actions/formal-extract-test/action.yml
  - .github/actions/formal-extract-verify/action.yml
  - .github/actions/setup-fast-yaml/action.yml
  - .github/actions/setup-lean/action.yml
  - .github/actions/setup-mise/action.yml
  - .github/actions/tool-pins/action.yml
  - .config/mise/config.toml
  - .config/mise/mise.lock
  - .config/mise/check-pins.sh
  - .github/dependabot.yml
  - .github/codecov.yml
  - .github/labeler.yml
  - deny.toml
  - .gitleaks.toml
  - osv-scanner.toml
  - fuzz/osv-scanner.toml
  - rust-toolchain.toml
  - .cargo/config.toml
verified: 2026-12-15
---

# Spec 078: CI pipeline and supply-chain gates

Part of [[MOC-specs]]; see [[constitution]]. Release is in [[079-release-pipeline/spec]].

> [!info] Verification (2026-11-15)
> Implemented. `.github/workflows/ci.yml` (903 lines), `dependabot-automerge.yml`, `labeler.yml`, `dependabot.yml`, `codecov.yml`, `deny.toml`, `osv-scanner.toml`, `rust-toolchain.toml`, `.cargo/config.toml` read in full. Related history: #180/#383 (JS tests in CI), #327/#344 (wasm native tests), #318 (demo in workspace). Since then: #588 (least-privilege permissions), #615 (per-feature matrix), #608 (MSRV job), #616 (dependabot proposes majors) and #619 (bench A/B procedure) are done.

## Overview

**Problem.** A multi-crate, multi-language repository (stable default toolchain, nightly only for Miri and fuzz) (Rust, wasm, TypeScript) needs fast, path-aware checks and supply-chain gates that merge safely.

**Goal.** Describe the CI jobs, triggers, required-status aggregator, coverage reporting, security scans and dependency automation.

**Out of scope.** Tag-triggered release ([[079-release-pipeline/spec]]); local pre-commit commands (`CLAUDE.md`).

## Functional Requirements

### FR-001 Triggers and concurrency
CI shall run on push and pull_request to `main`/`develop`, on `merge_group` for `main`, weekly on schedule (`39 17 * * 6`, Saturday), and on manual dispatch; runs in the same workflow/ref cancel in-progress ones. Workflow env: `RUSTFLAGS=-D warnings`, `CARGO_INCREMENTAL=0`, `CARGO_NET_RETRY=10`, `RUST_BACKTRACE=short`, `SCCACHE_SKIP_CACHE_CHECK=true`.
Status: done.

### FR-002 Change detection
Job `changes` (dorny/paths-filter) shall output `rust` (core, domain, wasm, demo, bench, fuzz, root Cargo files, toolchain, `.cargo`, the workflow), `wasm` (wasm, domain, core, root Cargo files, toolchain, workflow), `js` (`crates/pjs-js-client/**`, workflow), `formal_extract` (sources only: `json_tree.rs`, `error.rs`, `json_path.rs`, `formal/Extracted/**`, `formal/Pjs/Model.lean`, `formal/Pjs/Model/**`, `formal/lean-toolchain`, `ci.yml`, `formal.yml` and the `formal-extract`, `setup-lean` and `setup-rust` actions; no `Cargo.lock` or manifests, whose drift the nightly run covers) and `formal` (`formal/**`, the harness crate, the sources and specs the oracle comparison depends on, manifests, toolchain, `.cargo`, the workflows and setup actions). Downstream jobs run when their output is true, or on push, schedule or manual dispatch; the formal jobs follow FR-019.
Every output except `bench` also includes `.config/mise/**` and the `setup-mise` action, and `rust` and `wasm` include `tool-pins` (FR-020).
Status: done.

### FR-003 Rust quality gate
Job `quality` shall run `cargo fmt --all --check` (pinned toolchain) and `cargo clippy --workspace --all-features --all-targets -- -D warnings` (sccache + rust-cache), plus `cargo clippy -p pjs-wasm --target wasm32-unknown-unknown --all-targets -- -D warnings` (#881).
Status: done.

### FR-004 Build and test matrix
Job `build` shall build a nextest archive (`--workspace --exclude pjs-wasm --features default[,mimalloc] --lib --bins`) on ubuntu, macos and windows for allocators `system` and `mimalloc`; job `test` (needs `build`, `quality`) shall run each archive in 4 partitions (`--partition count:N/4 --no-fail-fast`). The macOS and Windows `system` legs add `--tests`, so the integration tests under `tests/` run on those platforms; on Linux they run in `coverage` (FR-009), except those of `pjs-demo`, which that job excludes and no Linux PR job runs (#908). `--workspace` unifies features, so no leg tests pure default features. The `mimalloc` legs run no integration tests outside Linux.
Status: done. Windows had not run the integration tests before #908.

### FR-005 Doctests and docs
Job `doctest` shall run `cargo test --workspace --exclude pjs-wasm --doc` on three OSes; job `docs` shall run `cargo doc --no-deps --all-features -p pjson-rs -p pjson-rs-domain` with `--deny rustdoc::broken_intra_doc_links --deny rustdoc::private_intra_doc_links --deny rustdoc::redundant_explicit_links`.
Status: done.

### FR-006 WASM jobs
Jobs `wasm-native-tests` (`cargo nextest run -p pjs-wasm --tests`), `wasm-bindgen-tests` (`wasm-pack test --node crates/pjs-wasm`, #880), `wasm-build` (matrix web/nodejs/bundler), `wasm-bundle-size`, `wasm-node-example`, `wasm-types-drift`, `wasm-package-validation` as specified in [[072-wasm-packaging-targets/spec]].
Status: done.

### FR-007 JS client job
Job `js-client-test` (matrix Node `22.20.0`, `24` and `26` (the `engines.node` floor and the newer LTS lines, #812, #1011), `fail-fast: false`; `npm ci --ignore-scripts`, downloads `wasm-build-web` into `crates/pjs-wasm/pkg`) shall run `npm run typecheck`, `npm run lint` and `npm test` in `crates/pjs-js-client`. It also runs `npm run build`, builds the `js_client_ws_fixture` example, and runs `npx jest --config jest.cross-stack.config.js` against `dist` with `PJS_WS_FIXTURE_BIN` (#731). It also runs for JS-only changes because `wasm-build` runs when `js` changed.
Status: done ([[022-ci-js-client-enforcement/spec]]; #180).

### FR-018 Instruction-count gate
Job `bench-instructions` (pull_request only, `needs.changes.outputs.bench`, 30 min, part of `ci-success`) shall compare every `gungraun_*` bench target (`gungraun_parser`, `gungraun_pjs`, `gungraun_client`; the builds pass `--cfg pjs_bench`) between the base commit and the head and fail when a benchmark present in both grew by more than 5% instructions ([[decisions/adr-002-instruction-count-bench-gate|ADR-002]], #777, #981):

- It installs Valgrind (up to three attempts) and, for each tree, `gungraun-runner` at the version locked in that tree's `Cargo.lock`.
- The base (a clean checkout of the base commit in `base-src`) builds into a target directory of its own under the runner temp directory and records the `base` baseline with the head toolchain. The head builds into the workspace `target`. The two share only `GUNGRAUN_HOME`, the baseline data: with a shared target directory Cargo reused the base artifacts for the head.
- The base runs the targets that exist in the base tree, the head those of the head tree (`--no-fail-fast`).
- The head run passes `--baseline=base --callgrind-limits='ir=5%'` under `pipefail`, with stderr captured. Then the job requires a `Compiling pjs-bench` line that names the head checkout, and an `Instructions` line with both counts for every benchmark that the base run measured, and fails otherwise: Gungraun passes when it finds no baseline.
- The output goes to the step summary.
- Exception to "Never add `RUSTFLAGS` that differ from local checks", approved by the user for the base build step only: it sets `RUSTFLAGS="-D warnings --cap-lints=warn"` and `CARGO_BUILD_WARNINGS=allow`, because a PR that bumps the toolchain cannot fix new lints in base code. The flags do not change instruction counts (measured on Linux, see the PR of #777). The head build and every other check keep denying warnings.

A benchmark that the baseline lacks is reported without a comparison and does not fail the job. An intended increase above 5% needs a limit change in the same PR; removing or renaming a gated benchmark needs a change of the check step. The `gungraun` dev-dependency is Linux-only and the `gungraun_*` targets have an empty `main` elsewhere.
Status: done; the gate runs on hosted runners from the pull request of #777 on.

### FR-008 Fuzz jobs
Jobs `fuzz` and `fuzz-explore` as specified in [[076-fuzz-targets/spec]].
Status: done.

### FR-009 Coverage
Job `coverage` shall run `cargo llvm-cov nextest --all-features --all-targets --workspace --exclude pjs-demo` and upload `lcov.info` to Codecov with `fail_ci_if_error: false`. `.github/codecov.yml` sets project target 70% (threshold 2%) and patch target 75%, both `informational: true`, flags for core/domain/wasm and components (domain, security, application, infrastructure, parser, wasm). Coverage never fails a PR.
Status: done as reporting; there is no enforced gate.

### FR-010 Supply-chain scans
Job `security-osv` (pull_request, merge_group, schedule) shall run `google/osv-scanner-action` honouring `osv-scanner.toml` (three ignored advisories, each with a stated reason) and `fuzz/osv-scanner.toml`. Job `security-deny` shall run `cargo deny check` on the root (`deny.toml` has no advisory ignores since #692 removed chrono; RUSTSEC-2026-0543 is no longer ignored anywhere) and `check advisories bans sources` on `fuzz/Cargo.toml`. `deny.toml`: `yanked = "deny"`, allowed licenses MIT, Apache-2.0 (+LLVM-exception), BSD-2/3-Clause, ISC, Unicode-3.0, 0BSD, Zlib; `ring` license clarified; `multiple-versions = "warn"`; `unknown-registry`/`unknown-git = "warn"`; registry limited to crates.io.
Status: done.

### FR-015 Feature matrix and MSRV
Job `feature-matrix` (default stable toolchain, `cargo-hack`) shall run `cargo hack check -p pjson-rs -p pjson-rs-domain --each-feature --keep-going`, so every feature compiles on its own and one run reports every broken combination (#615). Its `Check each feature` step sets no `CARGO_BUILD_WARNINGS` override and omits `--no-dev-deps`: cargo warnings are denied through `.cargo/config.toml`, so an unused dependency in a feature subset fails the step (#906). Then `Check test targets per feature` runs `cargo hack check -p pjson-rs --tests --each-feature --include-features websocket-server,websocket-client,compression,http-server --keep-going` (#662) and `Check pjs_bench benches` compiles `client_apply_patches` and `gungraun_client` with `--cfg pjs_bench`. Job `msrv` ("MSRV") shall run `cargo check -p pjson-rs --all-features --locked` on 1.100.0, then `cargo check -p pjson-rs-domain -p pjs-wasm --locked` and `cargo check -p pjs-wasm --target wasm32-unknown-unknown --locked` on 1.89.0; `rust-version` is 1.89 on `pjson-rs-domain` and `pjs-wasm` and 1.100 on `pjson-rs` (#806). The default toolchain is newer than both (#1012).

Job `semver` ("Public API (semver)", pull_request with `rust` changes) shall run `cargo semver-checks -p pjson-rs -p pjson-rs-domain` against the published release. It is not part of `ci-success`: a breaking change lands before the version bump, and the release workflow is the gate (#1017).
Status: done.

### FR-011 Required-status aggregator
Job `ci-success` (`if: always()`) shall fail when any of quality, feature-matrix, msrv, miri, bench-instructions, fuzz, build, test, doctest, docs, wasm-native-tests, wasm-bindgen-tests, coverage, wasm-build, wasm-bundle-size, wasm-node-example, wasm-types-drift, wasm-package-validation, security-osv, security-deny, js-client-test, changes, formal-build, formal-test, formal-verify, formal-diff, formal-extract, formal-extract-test, formal-extract-verify finished `failure` or `cancelled`; skipped counts as pass. It also fails when `formal-build` succeeded and `formal-verify` did not, or `formal-extract` succeeded and `formal-extract-verify` did not. The verdict of the formal gate is `ci-success`. `fuzz-explore` and `semver` are not part of it.
Status: done.

### FR-012 Toolchain and compile flags
`rust-toolchain.toml` shall select the stable channel `1.101.0` with `rustfmt`, `clippy` and targets `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`; no dated nightly is the default any more (#813). Formatting is plain `cargo fmt` (no `+nightly`). `.cargo/config.toml` sets `-C target-cpu=native` for x86_64 and aarch64 hosts (CI `RUSTFLAGS` env overrides it) and `build.warnings = "deny"` (#795). `ci.yml` keeps the global `RUSTFLAGS: "-D warnings"` (steps that set their own `RUSTFLAGS` repeat `-D warnings`); `release.yml` uses `CARGO_BUILD_WARNINGS: deny`.
`rust-toolchain.toml` is the single source of truth for the default toolchain: every job in `ci.yml` and `release.yml` installs it through the local composite action `.github/actions/setup-rust`, which reads `channel` from the file, or takes the `toolchain` input, with per-job `components` and `targets` inputs. The action installs only a toolchain whose channel manifest digest is pinned in its `MANIFEST_PINS` (an exact version or a dated nightly), so that no check of a toolchain depends on classical TLS alone (#978): it downloads the manifest, compares the SHA-256, downloads the archives into a local mirror and runs the preinstalled `rustup toolchain install` with `RUSTUP_DIST_SERVER=file://` of that mirror, replacing a toolchain of the same name. It then exports `RUSTUP_TOOLCHAIN` (which overrides `rust-toolchain.toml`) and `RUSTUP_AUTO_INSTALL=0` for the rest of the job. Nightly is used only by the `miri` and `fuzz` jobs (`fuzz-explore` included), which pass one dated nightly through the `toolchain` input from the single workflow-level `NIGHTLY_TOOLCHAIN` env value in `ci.yml` (currently `nightly-2026-12-24`); `.config/mise/config.toml` repeats it for local tasks and `check-pins.sh` fails when the two differ. The `msrv` job uses the same action with `1.100.0` and `1.89.0`. Dependabot scans the action via `directories: ["/", "/.github/actions/*"]`. Bumping a toolchain is an edit of `channel` (or `NIGHTLY_TOOLCHAIN`, and `rust-version` where an MSRV moves) plus its pin, one PR with the full check suite (#651). A mismatch of an existing pin is investigated, not re-pinned.
Status: done.

### FR-013 Action pinning
All actions shall be pinned to full commit SHAs with a trailing version comment (user rule; observed in every `uses:`).
Status: done.

### FR-014 Dependency automation
`dependabot.yml` shall schedule weekly (Monday 09:00 GMT) updates for cargo (`/`), cargo (`/fuzz`), npm (`/crates/pjs-js-client`, minor and patch grouped, commit prefix `chore` with scope, labels `dependencies` + `pjs-js-client`, #693) and github-actions, each with a 7-day `cooldown` for cargo, cargo `/fuzz` and github-actions (npm already had it; security updates are not delayed, #723), grouping minor and patch updates, also proposing semver-major updates (#616), commit prefix `chore` (cargo) / `ci` (actions), labels `dependencies` + ecosystem. `dependabot-automerge.yml` (pull_request, only when the PR author is `dependabot[bot]`) has two jobs. `guard` (`pull-requests: read`, no third-party action) lists the files of the PR through the API, all pages, and allows the second job only when `dependabot-automerge.yml` is not among them: the actions that run with a write token are pinned only there, so a PR that bumps one is merged by hand (#928). The second job (`checks: read`, `contents: write`, `pull-requests: write`) shall wait for all other checks (`wait-on-check-action`, allowed `success,skipped,neutral`) then `gh pr merge --auto --squash` only when every updated dependency is a patch update or a minor update from a version already >= 1.0.0 (a 0.x minor is breaking), and label other updates `major-update`. `labeler.yml` (pull_request, only when the head repository is this one, because a fork's token is read-only, and not for Dependabot PRs, which carry their own labels and could bump the action itself) applies path labels from `.github/labeler.yml` (core, domain, benchmarks, application, infrastructure, rust, documentation, ci/cd, dependencies, security, performance, testing, wasm, pjs-demo, pjs-js-client).
Status: done.

### FR-016 Miri job
Job `miri` (ubuntu, `timeout-minutes: 20`; on rust changes, push, schedule, manual) shall install `NIGHTLY_TOOLCHAIN` (dated nightly) with `miri` and `rust-src` through the `setup-rust` composite action (`toolchain` input) and run `cargo miri test -p pjson-rs --lib -- parser::buffer_pool` with `MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-ignore-leaks"` (#716). Tree Borrows is required because crossbeam-epoch (via rayon in `BufferPool`) is rejected by Stacked Borrows; `-Zmiri-ignore-leaks` because rayon's global pool threads outlive `main`. Measured locally: 36 tests, about 14 s run time, about 100 s cold. It is part of `ci-success`.
Status: done.

### FR-017 Secret hygiene
`.gitignore` shall exclude `.env`, `.env.*` (with `!.env.example`), `*.pem`, `*.key`, `*.p12`, `*.pfx` and `secrets/`; `.gitleaks.toml` shall extend the default gitleaks rules and allowlist the RFC 6455 sample nonce `dGhlIHNhbXBsZSBub25jZQ==` used by the handshake tests (#697). No gitleaks CI job exists.
Status: done.

### FR-019 Formal model jobs
The Lean proof gate is split by trust, so project proof code never runs in a job that decides the verdict (when `formal` changed on pull_request, merge_group or push, and on manual dispatch; not on the weekly schedule). Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch.

- `formal-build` (untrusted: it elaborates project proof code, so nothing it reports is a verdict): `check-gate.sh build` runs `lake build` and `formal/scripts/Export.lean`, which writes the proofs as one `leanexport` NDJSON file (artifact `formal-proofs`, 1 day).
- `formal-test`: `lake build`, `formal/scripts/test-gate.sh` (the gate rejects cheating proof modules), `test-gates.sh approval`, `test-gates.sh mathlib` and `test-gates.sh rustup` (the Mathlib and nightly manifest pins reject tampering).
- `formal-verify` (verdict job, fresh runner, no cache, `needs: formal-build`, also runs after a failed build, where the missing export ends in a `proof_failed` event): checks that the path filter covers the trace, runs `formal/scripts/check-isolation.py` (the verify jobs run on `ubuntu-*`, restore no cache, `jdx/mise-action` only with `cache: false`, read no output of a build job and spell out no `mise` command, which could hide a `lake` call), then `check-gate.sh verify` on the downloaded export, then `check-approval.sh` against the base of the event.
- `formal-extract` (untrusted): `mise run formal:extract`, which fetches Charon and Aeneas, fails on drift, fetches Mathlib, builds L3 and exports its proofs.
- `formal-extract-test`: the L3 regression tests (`test-gates.sh axioms`). It repeats the L3 setup, including the Mathlib download (about 7 GB, no `actions/cache`).
- `formal-extract-verify` (verdict job, fresh runner, no cache, `needs: formal-extract`, `fetch-depth: 0`, `base` input): `check-axioms.sh verify` on the export plus the approval check of both levels.

The three L3 jobs get Mathlib only through `formal/Extracted/scripts/fetch-mathlib.sh`: it downloads the cache files (`lake exe cache get-`) into a new empty directory, compares the SHA-256 of their `sha256sum` list with `mathlib_cache_sha256` of `tools.toml`, and unpacks them only on a match (#947). The pin is renewed only together with a new Mathlib revision. `check-isolation.py` rejects any `lake` command spelled out in a verify job.

The verify jobs build only the statement modules from a sealed copy (`seal.sh`; no `Proofs/`), parse the export with the Lean `leanexport` parser and replay only the constants absent from their own environment with the kernel; the type, axiom and scan rules run on that result. `formal.yml` runs `formal-diff`, `formal-extract`, `formal-extract-test` and `formal-extract-verify` nightly and on manual dispatch.
`formal-diff` calls `mise run formal:oracle` and `formal:diff`; the verify jobs and test suites call the scripts directly. Lean, Python and `fy` come from `setup-lean` and `setup-fast-yaml` (FR-020).
Status: implemented locally (`test-gate.sh` 17 cases, `test-gates.sh axioms`, `approval`, `mathlib` and `rustup`, `check-isolation.py`). The Linux run of the new job graph is pending; a throwaway pull request whose `formal-verify` must fail is still to be run once.

### FR-020 Tool versions and local tasks
`.config/mise/config.toml` shall declare the Lean, `fy`, Python, Node, cargo-nextest, cargo-deny, cargo-hack, cargo-llvm-cov, cargo-semver-checks, wasm-pack, sccache and cargo-fuzz versions (CI runs the cargo-deny bundled with `cargo-deny-action`, not the mise one), and `mise.lock` shall record their SHA-256 for linux-x64, linux-arm64, macos-arm64 and windows-x64 (not for `cargo:cargo-fuzz`, which is built from source). Rust stays on rustup (FR-012), and Charon and Aeneas stay pinned in `formal/Extracted/tools.toml` (#971).

- The composite action `setup-mise` is the only place of the mise binary pin (version and SHA-256 per OS). It installs the tools named in `install_args` with `MISE_SAFE=1` `--locked` and no cache, and the action puts their install directories on `PATH`. The workflows set `MISE_TASK_RUN_AUTO_INSTALL=false`.
- Steps that install a tool themselves (`sccache-action`, `taiki-e/install-action` for cargo-fuzz and in `release.yml`, `setup-node` in `release.yml`) read the version through the composite action `tool-pins`. The Node matrix of FR-007 is a compatibility matrix and `gungraun-runner` follows `Cargo.lock` (FR-018); neither is a mise pin.
- The mise Lean version shall equal `formal/lean-toolchain` and `formal/Extracted/lean-toolchain`; `check-pins.sh` checks this in `setup-lean` and in the local tasks.
- `mise run formal:*` runs the formal gates locally and `mise run ci` the main Rust checks (not coverage, fuzz clippy, the feature matrix or semver). The MSRV toolchains of the `msrv` task repeat FR-015. `formal:extract` runs on Linux x86_64 and macOS arm64 only; a local `formal:verify` contains nothing, because the proofs were built on the same machine.

Status: tasks verified on macOS arm64; Linux, the hosted jobs and `release.yml` are not yet run.

## Non-Functional Requirements

- NFR-PERF-001: `bench-instructions` 30 min, `quality` 20 min, `build` 45 min, `test` 30 min, `coverage` 30 min, `fuzz` 30 min, `formal-build`, `formal-test`, `formal-verify` 30 min, `formal-extract`, `formal-extract-test`, `formal-extract-verify` 60 min timeouts.
- NFR-SEC-001: untrusted-PR safety: no workflow uses `pull_request_target`. `dependabot-automerge` and `labeler` use `pull_request` and check out no PR code; code bumped by a Dependabot PR does not get the write token before the merge (FR-014); `fuzz` jobs use `persist-credentials: false`.
- NFR-SEC-002: workflow-level `permissions` are `contents: read`; each job that needs more (`pull-requests: write`, `security-events: write`, publish `id-token: write`, release `contents: write`) declares it itself (#588).
- NFR-REL-001: a path-skipped job must not block merge (`ci-success` logic).

## Data Model

Job graph: `changes` -> {`quality`, `feature-matrix`, `fuzz`, `build`, `doctest`, `docs`, `wasm-native-tests`, `wasm-bindgen-tests`, `coverage`, `wasm-build`}; `build`+`quality` -> `test`; `wasm-build` -> {`wasm-bundle-size`, `wasm-node-example`, `wasm-types-drift`, `wasm-package-validation`, `js-client-test`}; `changes` -> {`miri`, `bench-instructions`, `formal-build`, `formal-test`, `formal-diff`, `formal-extract`, `formal-extract-test`}; `formal-build` -> `formal-verify`; `formal-extract` -> `formal-extract-verify`; independent: `msrv`, `security-osv`, `security-deny`, `fuzz-explore`; all required -> `ci-success`.

## Edge Cases and Errors

| Case | Behaviour |
|------|-----------|
| Docs-only PR | most jobs skipped, `ci-success` passes |
| JS-only PR | `wasm-build`, `js-client-test`, `wasm-types-drift`, `wasm-node-example` run |
| Scheduled run | everything incl. `fuzz-explore`, `security-*` |
| Codecov upload failure | ignored |
| `wasm-bundle-size` over limit | warning only |

## Success Criteria

1. `ci-success` is green on `main`.
2. `cargo deny check` and OSV scan pass without new ignores.

## Agent Boundaries

- Always: pin new actions to SHAs; extend `ci-success` when adding a job; keep the `ci.yml` path filter in sync with workspace layout.
- Approved by the user for #928: `dependabot-automerge` and `labeler` run on `pull_request` and raise the token permissions in their jobs.
- Ask first: adding required jobs that run on every PR (cost), raising permissions.
- Never: use `pull_request_target` with PR code checkout; add `RUSTFLAGS` that differ from local checks (one exception, FR-018).

## Open Questions

- Root `CLAUDE.md` says "Coverage threshold is enforced in CI"; `codecov.yml` is informational and uploads never fail.
- No benchmark job (see [[075-bench-suite/spec]]); the quiet-machine A/B procedure is documented in `crates/pjs-bench/README.md` (#619); `CLAUDE.md` and `.claude/rules` mention a `jemalloc` feature, but no `Cargo.toml` defines it (the matrix covers `system` and `mimalloc`).
- Demo integration tests are not exercised in PR CI ([[077-demo-servers/spec]]); the comment near `coverage` ("zero tests") is stale.
- Dependabot does not track the mise tools or the mise binary pin: bump them by hand with `mise lock` (#971). Node inputs are not tracked either: review the Node matrix each April and October (#743).
- `ci.yml` mentions `main, develop`; there is no `develop` branch convention elsewhere in the repo docs. [NEEDS CLARIFICATION]

## See Also

[[plan]] | [[079-release-pipeline/spec]] | [[022-ci-js-client-enforcement/spec]] | `CONTRIBUTING.md` | `SECURITY.md`
