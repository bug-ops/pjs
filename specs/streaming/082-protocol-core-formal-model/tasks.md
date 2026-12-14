---
aliases:
  - Protocol Core Formal Model Tasks
tags:
  - sdd
  - tasks
  - formal-verification
  - lean
created: 2026-12-14
status: draft
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[082-protocol-core-formal-model/plan]]"
---

# Implementation Tasks: Protocol Core Formal Model (Phase 1, L0)

> [!info] References
> **Spec**: [[082-protocol-core-formal-model/spec|spec]]. **Plan**: [[082-protocol-core-formal-model/plan|plan]]. **Total tasks**: 11

## Progress

- [x] T001: Deterministic patch order (separate PR)
- [x] T002: `formal/` scaffold and trace
- [x] T003: Formalize FR-042-014, L0 model
- [x] T004: Harness crate and path differential tests
- [x] T005: Formalize FR-046-004 (L0)
- [x] T006: Formalize FR-044-026, L0 model
- [x] T007: Formalize FR-044-027, L0 model
- [x] T008: Formalize FR-082-002, L0 model
- [x] T009: Formalize FR-082-003 (L0)
- [x] T010: `formal-diff` CI job
- [x] T011: Spec sync and Phase 1 gate report

## Dependency Graph

```mermaid
graph TD
    T001[T001 tie order PR] --> T007
    T002[T002 scaffold] --> T003[T003 json and paths]
    T003 --> T004[T004 harness]
    T004 --> T005[T005 Set]
    T005 --> T006[T006 skeleton and plan]
    T006 --> T007[T007 order and framing]
    T007 --> T008[T008 reconstruction]
    T008 --> T009[T009 depth limits]
    T009 --> T010[T010 formal-diff]
    T010 --> T011[T011 sync]
```

---

### T001: Deterministic patch order

**Context**: `plan_patches` orders equal priorities by `HashMap` iteration. The oracle compares exact order, so this fix is a prerequisite and ships as its own PR closing #920.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-027]]
**Acceptance criteria**:
- [x] Equal inputs give identical patch order; order is priority descending, then path ascending by UTF-8 key bytes
- [x] Test with several equal-priority members, including keys that differ only in case or contain `.`
- [x] `pjs-bench` shows no regression above 10%
- [x] CHANGELOG entry; FR-044-027 status and spec 044 status updated by the sdd agent
**Dependencies**: none
**Files**: `crates/pjs-domain/src/services/patch_plan.rs`, `CHANGELOG.md`
**Complexity**: low

---

### T002: `formal/` scaffold and trace

**Context**: Foundation for all later tasks (deviation 1: moved here from Phase 0).
**Spec reference**: [[082-protocol-core-formal-model/spec|spec]] NFR-COMPAT-082-001
**Acceptance criteria**:
- [x] Scaffolded with the `init-project --formal` scripts, package `Pjs`, toolchain `leanprover/lean4:v4.36.0`, `lake-manifest.json` committed
- [x] `trace.yaml` lists FR-042-014, FR-044-026, FR-044-027, FR-046-004, FR-082-002, FR-082-003 with `source`, `kind`, `target`, `modules`
- [x] `formal_candidates_marked` event recorded under `formal/events/`
- [x] `formal-build` runs `check-gate.sh --level L0`; actions pinned by SHA
- [x] `cargo build` needs no Lean
**Dependencies**: none
**Files**: `formal/**`, `.github/workflows/formal.yml`, `.gitignore`
**Complexity**: medium

---

### T003: Formalize FR-042-014, L0 model

**Context**: Value model (FR-082-001) and path render/parse; the warm-up candidate that exercises the whole process.
**Spec reference**: FR-082-001, [[042-domain-crate-contract-and-value-objects/spec|FR-042-014]], FR-042-011
**Acceptance criteria**:
- [x] `Pjs/Model/Json.lean` and `Path.lean` as total functions, `parse` parameterized by `idxMax`, escape table as in FR-042-011
- [x] `Oracle.lean` answers `path_render` and `path_parse` with the tagged protocol; `lake build` green
- [x] `formal_model_drafted` event recorded
**Dependencies**: T002
**Files**: `formal/Pjs/Model/{Json,Path}.lean`, `formal/Pjs/Model.lean`, `formal/Pjs.lean`, `formal/Oracle.lean`, `formal/trace.yaml`
**Complexity**: medium

---

### T004: Harness crate and path differential tests

**Context**: The shared bridge between Rust and the oracle.
**Spec reference**: NFR-MNT-082-001, [[042-domain-crate-contract-and-value-objects/spec|FR-042-014]]
**Acceptance criteria**:
- [x] `crates/pjs-formal-tests` (`publish = false`, not in `default-members`, MSRV matching `pjson-rs`), workspace lints pass
- [x] Non-ignored proptest: conversion round-trip is the identity, including `-0.0`, `u64` extremes, special keys
- [x] `tests/oracle_diff.rs` `#[ignore]` covers `path_render` and `path_parse`, including arbitrary strings for parsing; 0 divergences
- [x] Contracts of section 12 for encode/decode hold
**Dependencies**: T003
**Files**: `crates/pjs-formal-tests/**`, `Cargo.lock`
**Complexity**: medium

---

### T005: Formalize FR-046-004 (L0)

**Context**: The applier the reconstruction law depends on.
**Spec reference**: [[046-json-reconstruction/spec|FR-046-004]]
**Acceptance criteria**:
- [x] `Model/Patch.lean` defines `Set` and its four error cases
- [x] `apply_set` op compared with `JsonReconstructor` (one `Skeleton` frame plus one `Set` patch frame): equal state, or equal error kind and payload with state unchanged
- [x] Arbitrary state, path and value, including non-resolving paths
**Dependencies**: T004
**Files**: `formal/Pjs/Model/Patch.lean`, `formal/Oracle.lean`, `crates/pjs-formal-tests/**`
**Complexity**: low

---

### T006: Formalize FR-044-026, L0 model

**Context**: Skeleton and plan, the second candidate.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-026]]
**Acceptance criteria**:
- [x] `Model/Plan.lean`: skeleton, walk over sorted keys, pruning, `withheld`; priority as a parameter
- [x] `skeleton` and `plan` ops agree (patch comparison order-insensitive until T007); `max_depth` in `{0..4, 64}`, thresholds that withhold and do not
- [x] A missing priority-table entry is a protocol error
- [x] The depth cap is exercised: documents deeper than 64 object levels with `max_depth` above 64, built directly (the `JsonData` deserializer rejects them); the tagged encoding adds 3 JSON levels per object level, so the harness codec must get past `serde_json`'s recursion limit of 128
**Dependencies**: T005
**Files**: `formal/Pjs/Model/Plan.lean`, `formal/Oracle.lean`, `crates/pjs-formal-tests/**`
**Complexity**: high

---

### T007: Formalize FR-044-027, L0 model

**Context**: Exact order and framing; needs the fixed code.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-027]]
**Acceptance criteria**:
- [x] `Model/Order.lean`: path order and stable priority sort; chunking
- [x] `plan` compares exact order; `chunk` and `frames` agree for `m >= 1`, every chunk non-empty
- [x] Skeleton first, completion last, sequences and chunk priority = maximum asserted
**Dependencies**: T001, T006
**Files**: `formal/Pjs/Model/Order.lean`, `formal/Oracle.lean`, `crates/pjs-formal-tests/**`
**Complexity**: medium

---

### T008: Formalize FR-082-002, L0 model

**Context**: The main candidate: reconstruction over arbitrary delivery orders.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-002]]
**Acceptance criteria**:
- [x] `reconstruct` op returns the trajectory of states for a list of distinct patch indices (any subset, any order); Rust feeds one patch per frame
- [x] Trajectories equal for generated full permutations and for proper subsets in any order
- [x] Thresholds both withhold and do not; final state equals the source when nothing is withheld
- [x] Projection clause asserted on Rust outputs when values are withheld: agreement at and below delivered paths, no other non-object value or empty object except the undelivered root
- [x] Intermediate states asserted on Rust outputs: paths incomparable with every applied path keep their skeleton value
**Dependencies**: T007
**Files**: `formal/Oracle.lean`, `crates/pjs-formal-tests/**`
**Complexity**: medium

---

### T009: Formalize FR-082-003 (L0)

**Context**: Depth limits, checked on Rust outputs.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-003]]
**Acceptance criteria**:
- [x] Harness asserts patch path length `<= min(max_depth, 64)` and state depth `<=` source depth on every generated case, including the cases deeper than 64 from T006
**Dependencies**: T008
**Files**: `crates/pjs-formal-tests/tests/oracle_diff.rs`
**Complexity**: low

---

### T010: `formal-diff` CI job

**Context**: Keeps model and code linked.
**Spec reference**: SC-001, SC-002
**Acceptance criteria**:
- [x] Runs `cargo test -p pjs-formal-tests --test oracle_diff -- --ignored` with `FORMAL_ORACLE` and `PROPTEST_CASES` on PRs touching `formal/` or traced modules (run 49360953482); a nightly run with several times more cases is configured in `formal.yml`
- [x] `.lake` cache; actions pinned by SHA
- [x] Required only after T001 is merged (T001 merged in #931; `formal-diff` is in `CI Success`, which the `main` ruleset requires)
- [x] Both runs set `PROPTEST_CASES` to at least 256 for the random search for divergences; branch coverage comes from the fixed witnesses in `tests/oracle/witnesses.rs` and does not depend on the case count
**Dependencies**: T009
**Files**: `.github/workflows/ci.yml`, `.github/workflows/formal.yml`, `.github/actions/{setup-lean,formal-diff}/action.yml`
**Status**: done for pull requests (run 49360953482). Excluded: the nightly run cannot be observed before merge; its first run is tracked in #938
**Complexity**: low

---

### T011: Spec sync and Phase 1 gate report

**Context**: Keep specs truthful and record the data for the Phase 1 to 2 decision.
**Spec reference**: [[082-protocol-core-formal-model/spec|spec]]
**Acceptance criteria**:
- [x] Completed tasks ticked, deviations recorded, statuses and MOC updated (sdd agent only)
- [x] Gate and oracle output, costs and divergences found are reported for the go/no-go decision
**Dependencies**: T010
**Files**: `specs/**`
**Complexity**: low

---

## Next (not in this phase, no checkboxes)

Plan Phase 2 (L1): statements, witnesses, proof stubs and `trace.yaml` entries for FR-042-014, FR-044-026, FR-044-027 and FR-082-002; critic `spec_strength` review; human approval. Its tasks are written after the Phase 1 go/no-go.

## Implementation Notes

- A divergence is never fixed by changing the comparison or narrowing a generator; it becomes a bug-fix chain or a model fix.
- Workspace lints warn on `unwrap`/`expect`; test code needs a scoped `#[expect(..., reason = "...")]`.

## See Also

- [[082-protocol-core-formal-model/spec|spec]]
- [[082-protocol-core-formal-model/plan|plan]]
- [[MOC-specs]]
