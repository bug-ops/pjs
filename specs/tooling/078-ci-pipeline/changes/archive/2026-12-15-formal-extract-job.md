---
aliases:
  - Formal Extraction Job Delta
tags:
  - sdd
  - delta
  - ci
created: 2026-12-14
status: merged
issue: 945
related:
  - "[[078-ci-pipeline/spec]]"
  - "[[082-protocol-core-formal-model/changes/archive/2026-12-15-phase-4a-l3]]"
---

# Delta: `formal-extract` job and L3 approval check

> [!note] Merged
> Applied to [[078-ci-pipeline/spec|spec 078]] on 2026-12-15, after the first Linux run (run 49418296601, #951).

## MODIFIED

### FR-002

Old:

Job `changes` (dorny/paths-filter) shall output `rust` (core, domain, wasm, demo, bench, fuzz, root Cargo files, toolchain, `.cargo`, the workflow), `wasm` (wasm, domain, core, root Cargo files, toolchain, workflow), `js` (`crates/pjs-js-client/**`, workflow) and `formal` (`formal/**`, the harness crate, the sources and specs the oracle comparison depends on, manifests, toolchain, `.cargo`, the workflows and setup actions). Downstream jobs run when their output is true, or on push, schedule or manual dispatch; the formal jobs follow FR-019.
Status: done.

New:

Job `changes` (dorny/paths-filter) shall output `rust` (core, domain, wasm, demo, bench, fuzz, root Cargo files, toolchain, `.cargo`, the workflow), `wasm` (wasm, domain, core, root Cargo files, toolchain, workflow), `js` (`crates/pjs-js-client/**`, workflow), `formal_extract` (sources only: `json_tree.rs`, `error.rs`, `json_path.rs`, `formal/Extracted/**`, `formal/Pjs/Model.lean`, `formal/Pjs/Model/**`, `formal/lean-toolchain`, `ci.yml`, `formal.yml` and the `formal-extract`, `setup-lean` and `setup-rust` actions; no `Cargo.lock` or manifests, whose drift the nightly run covers) and `formal` (`formal/**`, the harness crate, the sources and specs the oracle comparison depends on, manifests, toolchain, `.cargo`, the workflows and setup actions). Downstream jobs run when their output is true, or on push, schedule or manual dispatch; the formal jobs follow FR-019.
Status: done.

### FR-011

Old:

Job `ci-success` (`if: always()`) shall fail when any of quality, feature-matrix, msrv, miri, fuzz, build, test, doctest, docs, wasm-native-tests, wasm-bindgen-tests, coverage, wasm-build, wasm-bundle-size, wasm-node-example, wasm-types-drift, wasm-package-validation, security-osv, security-deny, js-client-test, changes, formal-build, formal-diff finished `failure` or `cancelled`; skipped counts as pass. `fuzz-explore` is not part of it.
Status: done.

New:

Job `ci-success` (`if: always()`) shall fail when any of quality, feature-matrix, msrv, miri, fuzz, build, test, doctest, docs, wasm-native-tests, wasm-bindgen-tests, coverage, wasm-build, wasm-bundle-size, wasm-node-example, wasm-types-drift, wasm-package-validation, security-osv, security-deny, js-client-test, changes, formal-build, formal-diff, formal-extract finished `failure` or `cancelled`; skipped counts as pass. `fuzz-explore` is not part of it.
Status: done.

### FR-019

Old:

Job `formal-build` shall fail when a `crates/` or `specs/` path listed in `formal/trace.yaml` is missing from the `formal` filter, and shall run the Lean proof gate (`check-gate.sh`, each requirement at its target level, statement approval required) when `formal` changed (pull_request, merge_group, push) and on manual dispatch. Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch. Neither runs on the weekly schedule. `formal.yml` shall run the differential tests nightly (`23 2 * * *`) and on manual dispatch (`workflow_dispatch`) with 20000 cases through the same composite action `.github/actions/formal-diff`; both install Lean through `.github/actions/setup-lean`.
Status: implemented. Both `ci.yml` jobs passed on a pull request (run 49360953482: `formal-build` 25 s, `formal-diff` 2 min 24 s); `formal.yml` passed once, dispatched by hand on `main` (run 49373888814, 20000 cases, 6 min 21 s; #938).

New:

Job `formal-build` shall fail when a `crates/` or `specs/` path listed in `formal/trace.yaml` is missing from the `formal` filter, and shall run the Lean proof gate (`check-gate.sh`, each requirement at its target level, statement approval required) when `formal` changed (pull_request, merge_group, push) and on manual dispatch; after the gate it shall run `formal/Extracted/scripts/check-approval.sh` against the base of the event (merge group base, pull request base branch, pushed branch, else `main`), which needs full history and no Mathlib, and then `formal/Extracted/scripts/test-gates.sh approval`. Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch. Neither runs on the weekly schedule. `formal.yml` shall run the differential tests nightly (`23 2 * * *`) and on manual dispatch (`workflow_dispatch`) with 20000 cases through the same composite action `.github/actions/formal-diff`; all install Lean through `.github/actions/setup-lean`.
Job `formal-extract` (60 min) shall run on pull_request when `formal_extract` changed, and nightly and on manual dispatch from `formal.yml`, through the composite action `.github/actions/formal-extract`: fetch the SHA-256-pinned Aeneas release, re-extract and fail on drift from `Generated/`, fetch the Mathlib cache without `actions/cache`, `lake build`, and check that `set_refines` has the type `setRefines` and the axioms of every L3 declaration, then run `formal/Extracted/scripts/test-gates.sh axioms` ([[082-protocol-core-formal-model/changes/archive/2026-12-15-phase-4a-l3|FR-082-004]]). It is the only job that downloads Mathlib.
Status: implemented. `formal-build` with the approval check and its tamper tests, `formal-diff` and `formal-extract` passed on Linux on a pull request (run 49418296601, #951: `formal-build` 32 s, `formal-diff` 2 min 36 s, `formal-extract` 6 min 48 s, its first run). The nightly `formal-extract` in `formal.yml` has not run yet. Earlier, `formal-build` and `formal-diff` passed in run 49360953482; `formal.yml` passed once, dispatched by hand on `main` (run 49373888814, 20000 cases, 6 min 21 s; #938).

### Non-Functional Requirements and Data Model

NFR-PERF-001: add `formal-build` 30 min and `formal-extract` 60 min. Job graph: `changes` -> {..., `formal-extract`}.

## See Also

- [[078-ci-pipeline/spec|spec 078]]
