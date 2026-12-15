---
aliases:
  - Protocol Core Formal Model Tasks
tags:
  - sdd
  - tasks
  - formal-verification
  - lean
created: 2026-12-14
status: implemented
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[082-protocol-core-formal-model/plan]]"
---

# Implementation Tasks: Protocol Core Formal Model (Phase 1 L0, Phase 2 L1, Phase 3 L2, Phase 4a L3, Phase 4b L3 proof)

> [!info] References
> **Spec**: [[082-protocol-core-formal-model/spec|spec]]. **Plan**: [[082-protocol-core-formal-model/plan|plan]]. **Total tasks**: 33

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
- [x] T012: Formalize FR-042-014 (L1)
- [x] T013: Formalize FR-044-026 (L1)
- [x] T014: Formalize FR-044-027 (L1)
- [x] T015: Formalize FR-082-002 (L1)
- [x] T016: Statement review and approval
- [x] T017: `formal-build` without the level cap
- [x] T018: Prove FR-042-014 (L2)
- [x] T019: Prove FR-044-026 (L2)
- [x] T020: Prove FR-044-027 (L2)
- [x] T021: Prove FR-082-002 (L2)
- [x] T022: Raise targets to L2 and record the proof cost
- [x] T023: Rewrite `json_tree` for extraction
- [x] T024: `formal/Extracted` package and scripts
- [x] T025: Extract, state FR-082-004, prove witnesses
- [x] T026: Benchmark gate
- [x] T027: CI: approval check and `formal-extract`
- [x] T028: Spec delta for Phase 4a
- [x] T029: L3 statement review and approval
- [x] T030: Limitation issue and CHANGELOG
- [x] T031: Prove `set_refines` (Phase 4b)
- [x] T032: Strict `check-axioms.sh` and `test-gates.sh` for the proof
- [x] T033: Spec delta for Phase 4b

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
    T011 --> T012[T012 path statements]
    T011 --> T013[T013 plan statements]
    T013 --> T014[T014 order statements]
    T013 --> T015[T015 reconstruction statements]
    T012 --> T016[T016 approval]
    T014 --> T016
    T015 --> T016
    T016 --> T017[T017 CI level]
    T016 --> T018[T018 path proofs]
    T016 --> T019[T019 plan proofs]
    T019 --> T020[T020 order proofs]
    T019 --> T021[T021 reconstruction proofs]
    T018 --> T022[T022 targets and cost]
    T020 --> T022
    T021 --> T022
    T022 --> T023[T023 rewrite]
    T030[T030 issue] --> T023
    T029[T029 approval] --> T031[T031 proof]
    T031 --> T032[T032 strict gates]
    T031 --> T033[T033 spec delta]
    T032 --> T033
    T023 --> T024[T024 package]
    T024 --> T025[T025 statement]
    T023 --> T026[T026 benchmarks]
    T025 --> T027[T027 CI]
    T025 --> T028[T028 spec delta]
    T025 --> T029[T029 approval]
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
**Status**: done for pull requests (run 49360953482). The first nightly-equivalent run of `formal.yml`, dispatched by hand on `main` (run 49373888814), passed at 20000 cases (#938)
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

### T012: Formalize FR-042-014 (L1)

**Context**: Path round-trip laws.
**Spec reference**: [[042-domain-crate-contract-and-value-objects/spec|FR-042-014]]
**Acceptance criteria**:
- [x] One `def ... : Prop` per clause, quoting the requirement; proof stubs with `sorry` in `Proofs/`; `trace.yaml` entry
- [x] Every premise is satisfied by a proved witness
- [x] No false case found on random inputs against the model
- [x] `check-gate.sh --allow-unapproved --level L1` passes
**Dependencies**: T011
**Files**: `formal/Pjs/{Spec,Proofs}/Path.lean`, `formal/trace.yaml`
**Complexity**: medium

---

### T013: Formalize FR-044-026 (L1)

**Context**: Coverage, duplicates, withholding and admission over the spec's frontier paths.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-026]]
**Acceptance criteria**:
- [x] One `def ... : Prop` per clause, quoting the requirement; proof stubs with `sorry` in `Proofs/`; `trace.yaml` entry
- [x] Every premise is satisfied by a proved witness
- [x] No false case found on random inputs against the model
- [x] `check-gate.sh --allow-unapproved --level L1` passes
**Dependencies**: T011
**Files**: `formal/Pjs/{Spec,Proofs}/Plan.lean`, `formal/trace.yaml`
**Complexity**: medium

---

### T014: Formalize FR-044-027 (L1)

**Context**: Patch order and chunking.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-027]]
**Acceptance criteria**:
- [x] One `def ... : Prop` per clause, quoting the requirement; proof stubs with `sorry` in `Proofs/`; `trace.yaml` entry
- [x] Every premise is satisfied by a proved witness
- [x] No false case found on random inputs against the model
- [x] `check-gate.sh --allow-unapproved --level L1` passes
**Dependencies**: T013
**Files**: `formal/Pjs/Model/Order.lean`, `formal/Pjs/{Spec,Proofs}/Order.lean`, `formal/trace.yaml`
**Complexity**: medium

---

### T015: Formalize FR-082-002 (L1)

**Context**: Reconstruction in any delivery order.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-002]]
**Acceptance criteria**:
- [x] One `def ... : Prop` per clause, quoting the requirement; proof stubs with `sorry` in `Proofs/`; `trace.yaml` entry
- [x] Every premise is satisfied by a proved witness
- [x] No false case found on random inputs against the model
- [x] `check-gate.sh --allow-unapproved --level L1` passes
**Dependencies**: T013
**Files**: `formal/Pjs/{Spec,Proofs}/Reconstruct.lean`, `formal/trace.yaml`
**Complexity**: medium

---

### T016: Statement review and approval

**Context**: A human approves what the statements say.
**Spec reference**: [[082-protocol-core-formal-model/spec|spec]] SC-003
**Acceptance criteria**:
- [x] Critic `spec_strength` has no unresolved Critical or Significant finding
- [x] The user approved the statements and the lead recorded `statements_approved` for the current digest
**Dependencies**: T012, T014, T015
**Files**: `formal/events/**`
**Complexity**: low

---

### T017: `formal-build` without the level cap

**Context**: Plan section 9: the cap holds only until statements are approved.
**Spec reference**: [[078-ci-pipeline/spec|078]] FR-019
**Acceptance criteria**:
- [x] `formal-build` runs `check-gate.sh` without `--level L0` and passes (verified locally; the CI run is in the PR)
**Dependencies**: T016
**Files**: `.github/workflows/ci.yml`
**Complexity**: low

---

### T018: Prove FR-042-014 (L2)

**Context**: Path round-trip laws.
**Spec reference**: [[042-domain-crate-contract-and-value-objects/spec|FR-042-014]]
**Acceptance criteria**:
- [x] Every statement of the requirement is proved in `Proofs/`, no `sorry`, whitelisted axioms only
- [x] `Model.lean`, `Model/` and `Spec/` are unchanged, so the approval stays valid
- [x] `check-gate.sh` passes with the requirement at `target: L2`
**Dependencies**: T016
**Files**: `formal/Pjs/Proofs/Path.lean`
**Complexity**: high

---

### T019: Prove FR-044-026 (L2)

**Context**: Coverage, duplicates, withholding and admission.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-026]]
**Acceptance criteria**:
- [x] Every statement of the requirement is proved in `Proofs/`, no `sorry`, whitelisted axioms only
- [x] `Model.lean`, `Model/` and `Spec/` are unchanged, so the approval stays valid
- [x] `check-gate.sh` passes with the requirement at `target: L2`
**Dependencies**: T016
**Files**: `formal/Pjs/Proofs/Plan.lean`, `formal/Pjs/Proofs/Plan/`
**Complexity**: high

---

### T020: Prove FR-044-027 (L2)

**Context**: Patch order and chunking.
**Spec reference**: [[044-domain-entities-events-priority-heuristic/spec|FR-044-027]]
**Acceptance criteria**:
- [x] Every statement of the requirement is proved in `Proofs/`, no `sorry`, whitelisted axioms only
- [x] `Model.lean`, `Model/` and `Spec/` are unchanged, so the approval stays valid
- [x] `check-gate.sh` passes with the requirement at `target: L2`
**Dependencies**: T019
**Files**: `formal/Pjs/Proofs/Order.lean`
**Complexity**: medium

---

### T021: Prove FR-082-002 (L2)

**Context**: Reconstruction in any delivery order.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-002]]
**Acceptance criteria**:
- [x] Every statement of the requirement is proved in `Proofs/`, no `sorry`, whitelisted axioms only
- [x] `Model.lean`, `Model/` and `Spec/` are unchanged, so the approval stays valid
- [x] `check-gate.sh` passes with the requirement at `target: L2`
**Dependencies**: T019
**Files**: `formal/Pjs/Proofs/Reconstruct.lean`, `formal/Pjs/Proofs/Reconstruct/`
**Complexity**: high

---

### T022: Raise targets to L2 and record the proof cost

**Context**: The gate now rejects a `sorry` for these requirements.
**Spec reference**: [[082-protocol-core-formal-model/spec|spec]]
**Acceptance criteria**:
- [x] `trace.yaml` and the specs have `L2` for the four requirements
- [x] `check-gate.sh` at trace targets: 26 of 26 proved, 0 `sorry` (local run)
- [x] Proof cost recorded in the gate report
**Dependencies**: T018, T020, T021
**Files**: `formal/trace.yaml`, `specs/**`
**Complexity**: low

---

### T023: Rewrite `json_tree` for extraction

**Context**: Aeneas cannot model `?`/`ok_or` on `Result<&mut T, E>`.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] `resolve_mut` and `set` use `match`; signatures, errors and unchanged state on `Err` are the same
- [x] `TODO(#946)` marks the workaround
- [x] Tests, doctests, clippy, fmt and rustdoc gate pass (local run)
**Dependencies**: T030
**Files**: `crates/pjs-core/src/json_tree.rs`
**Complexity**: low

---

### T024: `formal/Extracted` package and scripts

**Context**: Separate package so that Mathlib stays out of `formal/`.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] Lake package, `tools.toml` with tag and SHA-256, `lean-toolchain` equal to `formal/`
- [x] `fetch-tools.sh`, `extract.sh`, `check-approval.sh`, `check-axioms.sh`; match, drift and approval cases checked locally
**Dependencies**: T023
**Files**: `formal/Extracted/**`
**Complexity**: medium

---

### T025: Extract, state FR-082-004, prove witnesses

**Context**: The L3 statement against the production crate.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] `Generated/` comes from `pjson_rs::json_tree::set`; `External/` holds no `axiom`
- [x] `setRefines` stated; `set_refines` is a `sorry` stub
- [x] Witnesses of `Ok` and `Err` in the model and in the extracted code use kernel axioms only
- [x] `lake build` passes (local run)
**Dependencies**: T024
**Files**: `formal/Extracted/{Generated,External,Spec,Proofs}/**`
**Complexity**: high

---

### T026: Benchmark gate

**Context**: Stop condition of #945; input to the decision on 4b.
**Spec reference**: [[082-protocol-core-formal-model/plan#Phase 4a: L3 Extraction|plan]]
**Acceptance criteria**:
- [x] `client_apply_patches` groups compared with the `main` baseline; no repeated regression above 10%
- [x] Numbers reported to the user
**Dependencies**: T023
**Files**: none
**Complexity**: low

---

### T027: CI: approval check and `formal-extract`

**Context**: Keeps the extraction and the approval linked to the code.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] `formal-build` runs `check-approval.sh`
- [x] `formal-extract` runs on pull requests (path filter) and nightly; actions pinned by SHA
- [x] Spec 078 FR-019 updated by a delta
**Dependencies**: T025
**Files**: `.github/workflows/{ci,formal}.yml`, `.github/actions/formal-extract/`, `specs/tooling/078-ci-pipeline/changes/archive/`
**Status**: done. First Linux run on a pull request passed (run 49418296601, #951: `formal-build` 32 s, `formal-extract` 6 min 48 s). The nightly run in `formal.yml` is configured and has not run yet
**Complexity**: medium

---

### T028: Spec delta for Phase 4a

**Context**: Record the requirement, trusted base, deviations and gate.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] Delta, plan section and tasks written; delta applied to the spec
**Dependencies**: T025
**Files**: `specs/streaming/082-protocol-core-formal-model/**`
**Complexity**: low

---

### T029: L3 statement review and approval

**Context**: A human approves the statement and the trusted models before merge.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] The user saw `Spec/SetRefines.lean`, `Spec/Witnesses.lean` and `External/*.lean` and answered
- [x] The lead wrote `approvals/<id>.yaml` in the commit of the statements; `check-approval.sh` passes
**Dependencies**: T025
**Files**: `formal/Extracted/approvals/`
**Complexity**: low

---

### T030: Limitation issue and CHANGELOG

**Context**: The workaround needs a tracked follow-up.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] #946 filed
- [x] `[Unreleased]` entry added
- [x] The entry links the PR number
**Dependencies**: none
**Files**: `CHANGELOG.md`
**Complexity**: low

---

### T031: Prove `set_refines` (Phase 4b)

**Context**: Replaces the `sorry` stub of #951; statements, witnesses, trusted models and approvals stay as approved (#950).
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] `set_refines` proved in `formal/Extracted/Proofs/` (8 modules, about 937 lines); `Spec/`, `External/`, `Generated/` and `approvals/` have an empty diff against `main`
- [x] `#print axioms Pjs.Extracted.set_refines` lists only `propext`, `Classical.choice`, `Quot.sound`
- [x] Total correctness: terminates without panic, every parent kind and both segment kinds handled (impl-critic review)
- [x] `lake build` passes for `formal/` and `formal/Extracted/`
**Dependencies**: T029
**Files**: `formal/Extracted/Proofs/**`
**Complexity**: high

---

### T032: Strict `check-axioms.sh` and `test-gates.sh` for the proof

**Context**: A proved `set_refines` must no longer be allowed to use `sorryAx` (NFR-SEC-082-002).
**Spec reference**: [[082-protocol-core-formal-model/spec|NFR-SEC-082-002]]
**Acceptance criteria**:
- [x] `check-axioms.sh` has no `allow-sorry`; the type check of `set_refines` is kept
- [x] `test-gates.sh` builds its cases on the real proof and has a new case rejecting `set_refines := by sorry` with "depends on sorryAx"
- [x] `check-axioms.sh` and `test-gates.sh axioms` (9 rejections) and `approval` (5 rejections) pass; the L2 gate reports 26 of 26 proved, `sorry_count` 0
**Dependencies**: T031
**Files**: `formal/Extracted/scripts/check-axioms.sh`, `formal/Extracted/scripts/test-gates.sh`
**Complexity**: medium

---

### T033: Spec delta for Phase 4b

**Context**: Record the proved status and the strict gate.
**Spec reference**: [[082-protocol-core-formal-model/spec|FR-082-004]]
**Acceptance criteria**:
- [x] Delta written and applied to spec, plan, tasks and MOC
**Dependencies**: T031, T032
**Files**: `specs/streaming/082-protocol-core-formal-model/**`, `specs/MOC-specs.md`
**Complexity**: low

---

## Implementation Notes

- A divergence is never fixed by changing the comparison or narrowing a generator; it becomes a bug-fix chain or a model fix.
- Workspace lints warn on `unwrap`/`expect`; test code needs a scoped `#[expect(..., reason = "...")]`.

## See Also

- [[082-protocol-core-formal-model/spec|spec]]
- [[082-protocol-core-formal-model/plan|plan]]
- [[MOC-specs]]
