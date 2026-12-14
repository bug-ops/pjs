---
aliases:
  - Protocol Core Formal Model
  - Lean Model of the Protocol Core
tags:
  - sdd
  - spec
  - stream
  - formal-verification
  - lean
created: 2026-12-14
status: implemented
priority: P3
code:
  - crates/pjs-domain/src/value_objects/json_data.rs
  - crates/pjs-domain/src/value_objects/json_path.rs
  - crates/pjs-domain/src/services/skeleton.rs
  - crates/pjs-domain/src/services/patch_plan.rs
  - crates/pjs-domain/src/entities/stream.rs
  - crates/pjs-core/src/stream/patch.rs
  - crates/pjs-core/src/json_tree.rs
  - crates/pjs-core/src/stream/reconstruction.rs
related:
  - "[[constitution]]"
  - "[[042-domain-crate-contract-and-value-objects/spec]]"
  - "[[044-domain-entities-events-priority-heuristic/spec]]"
  - "[[046-json-reconstruction/spec]]"
  - "[[019-jsondata-nan-handling/spec]]"
verified: 2026-12-14
---

# Spec 082: Protocol Core Formal Model

[[constitution]] | [[MOC-specs]] | Plan: [[082-protocol-core-formal-model/plan|plan]] | Tasks: [[082-protocol-core-formal-model/tasks|tasks]]

> [!info] Scope
> Pilot of Lean 4 verification (experimental). This spec holds only what no other spec owns: the JSON value model and the cross-cutting reconstruction and limit properties. Path laws are FR-042-014, plan coverage is FR-044-026, patch order and chunking are FR-044-027, `Set` semantics are FR-046-004.

## Overview

**Problem.** The protocol's central promise, that the skeleton plus the patches give back the source document in any delivery order, is covered only by example and probe tests.

**Goal.** An executable Lean model is compared with the Rust code on generated inputs (L0), and theorem statements about the model are approved by a human (L1) and later proved (L2).

**Covered.** `services::plan_patches` and `services::skeleton` (used by HTTP through `Stream` and by the WASM bindings), HTTP frame framing (`Stream::chunk_patches_for_commit`, `commit_frame_plan`), and `Set` application through `JsonReconstructor`.

**Out of scope.** `PriorityStreamer::analyze` ([[045-priority-stream-planning/spec|045]]), the WebSocket planner, the TypeScript client (its conformance to `Set` is not verified), WASM per-priority-level framing (the planner it uses is covered), the SIMD parser, transports, `Merge`/`Append`/`AppendStr`, and code extraction (L3).

**Addressing.** Paths use the custom JSONPath-like text grammar of FR-042-011, not RFC 6901 JSON Pointer.

## User Stories

### US-001: Reconstruction guarantee

AS A protocol implementer
I WANT the reconstruction law stated and checked against the Rust code
SO THAT a change to the planner or the applier cannot silently corrupt a receiver's document

```
GIVEN a document and a plan whose patches are applied to its skeleton in any order
WHEN no value was withheld by the threshold
THEN the result equals the source document
```

### US-002: Reviewable statements

AS A maintainer
I WANT each formal requirement stated in terms of paths and lists, not in terms of the planner's own walk
SO THAT approving a statement is not approving the implementation

```
GIVEN a theorem statement in formal/Pjs/Spec
WHEN it is reviewed
THEN it never refers to the planner's `walk` or other planner internals
```

## Functional Requirements

### FR-082-001

**JSON value model and equality** (definition, not formalized on its own).

```
value = null | bool | number(token) | string | array [value] | object
```

- An object is a list of members sorted by key with unique keys (`wf`), so equality of model values is structural equality.
- A number is its token only: the `serde_json` rendering of the held `i64`, `u64` or `f64`. A token is a float iff it contains `.`, `e` or `E`. `1` differs from `1.0`, and `-0.0` differs from `0.0`.
- Inputs come from parsing: numbers are finite ([[019-jsondata-nan-handling/spec|019]]) and duplicate keys are already resolved.
- This is not `JsonData` `==` (FR-042-010), which treats `±0.0` as equal and `NaN` as unequal to itself.

**Priority**: must
Status: done (`formal/Pjs/Model/Json.lean` defines the value and `wf`; the tagged codec is in `crates/pjs-formal-tests` and `formal/Oracle.lean`; values are compared by `crates/pjs-formal-tests/tests/oracle_diff.rs`).

### FR-082-002

**Reconstruction.** Let `d` be a document, `plan = plan_patches(d, thr, heuristic, max_depth)`, `md = min(max_depth, 64)`, and `skel` and `patches` the plan's skeleton and patches. "Applying" means `Set` as defined by FR-046-004.

WHEN patches of a plan are applied to its skeleton THE SYSTEM SHALL satisfy:

- **full**: if nothing was withheld, applying all patches to `skel` yields `d`;
- **projection**: the result `r` agrees with `d` at and below every delivered path; every non-object value or empty object of `r` lies at or below a delivered path, except an undelivered root, which is `{}` when `d` is an object and `md > 0`, and `null` otherwise;
- **order**: every permutation of the patches yields the same result;
- **intermediate**: for every sub-permutation of the patches (any subset, in any order) every `Set` succeeds, the state agrees with `d` at and below each applied path, a path incomparable with every applied path keeps its skeleton value, and the state is well formed.

**Priority**: must
**Formal**: invariant
**Formal target**: L2

Planned level: L3 next.
Status: done (behaviour). L0 model (`formal/Pjs/Model/`) compared with Rust by `crates/pjs-formal-tests/tests/oracle_diff.rs`, no divergence found; L1 statements in `formal/Pjs/Spec/Reconstruct.lean` (`reconstructFull`, `reconstructProjection`, `reconstructOrder`, `reconstructIntermediate`) approved by the user on 2026-12-14; proved (L2) in `formal/Pjs/Proofs/`, no `sorry`.

### FR-082-003

**Depth limits.** WHEN a plan is built with `max_depth` and applied THE SYSTEM SHALL keep every patch path no longer than `min(max_depth, 64)` segments and every intermediate state no deeper than the source document.

**Priority**: should
**Formal**: invariant
**Formal target**: L0

Status: done (behaviour and L0, its target): path length and state depth are asserted on Rust outputs by `crates/pjs-formal-tests/tests/oracle_diff.rs`.

## Non-Functional Requirements

### NFR-COMPAT-082-001

`cargo build`, `wasm-pack` and publishing SHALL NOT require Lean. The differential tests are `#[ignore]` and run in their own CI job.

### NFR-MNT-082-001

The harness is one crate, `pjs-formal-tests` (`publish = false`), that compares the Rust code against the Lean oracle. No other crate depends on it.

## Data Model

| Entity | Description |
|---|---|
| Model value | FR-082-001 |
| Path | segments `Key(string)` or `Index(n)`; total order of FR-044-027 |
| Frontier path | defined in FR-044-026 |
| Plan | skeleton, ordered `(path, value, priority)` patches, `withheld` flag |
| Priority assignment | a parameter `path -> priority`; the default heuristic is not modelled |

## Edge Cases and Error Handling

| Scenario | Expected behaviour |
|---|---|
| `d` is a scalar, array or empty object | the root is the only frontier path |
| `max_depth = 0` | the root is the only frontier path |
| Root withheld, `d` is an object, `md > 0` | result `{}`; `md = 0` or non-object `d` gives `null` |
| `Set` that does not resolve | error kind and payload equal in Rust and model; state unchanged |
| Keys that are empty or contain `.`, `[`, `]`, quotes, backslashes, controls, non-BMP | addressable and reconstructed |

## Success Criteria

| ID | Metric | Target |
|---|---|---|
| SC-001 | Divergences between Rust and the oracle in the `formal-diff` run | 0 |
| SC-002 | Lean toolchain needed by the regular build and test suite | no |
| SC-003 | L1 statements approved without unresolved vacuity findings | all four L1 requirements |

## Accepted Deviations from the Pilot Plan

Approved by the user; the source is the plan "Lean verification in pjs" (Phase 0).

1. The `formal/` scaffold and the `formal_candidates_marked` event move from Phase 0 to the first Phase 1 step.
2. "Path lookup is deterministic" is dropped as vacuous.
3. Tie order is priority descending, then path ascending, keys by UTF-8 bytes.
4. Non-increasing priority is claimed for patch frames only. The skeleton is first by position and may be outranked through priority overrides; behaviour is unchanged.
5. Limits (plan candidate 5) are at L0 only.
6. WASM per-level framing is out of scope; the `plan_patches` planner it uses stays covered.
7. `PriorityStreamer::analyze` is excluded, although the plan puts `stream` priority in scope.
8. Limits (plan candidate 5) cover depth only, not frame size.
9. "The skeleton is always first" is checked at L0 only, not stated as a theorem.
10. Approved on 2026-12-14: `formal-build` and `formal-diff` are jobs of `ci.yml` under a `formal` changes filter and part of `CI Success`, so both are required without a ruleset change; `formal.yml` holds only the nightly differential run ([[078-ci-pipeline/spec|078]] FR-019).

## Formalization Limit

Six requirements are tagged `Formal` across four specs against the usual limit of three; the justification is in [[082-protocol-core-formal-model/plan#Formal Requirements|plan]].

## Known Risk

Trace modules are whole files. From Phase 3 on, any change to `entities/stream.rs` or `stream/patch.rs` needs a green formal gate, although only chunking, `commit_frame_plan` and `Set` are traced. Accepted for Phase 0. The Phase 2 to 3 gate was to revisit it (move `chunk_patches_for_commit` into a small module or accept the wider gate); the user's decision there was go (2026-12-14: run Phases 2 to 4, statements approved). The code was not moved, so the wider gate applies.

Known limits of the formal gate:

- A proof module that extends Lean syntax can make the gate report an unproved theorem as proved (#942). The current proofs define no syntax extension; until the fix, a change under `formal/Pjs/Proofs/` needs review for one.
- A hashed reconstruction witness unfolds a Lean core internal, so a toolchain bump may force a new approval although no statement changes (#943).

## Agent Boundaries

### Always (without asking)
- Report gate and oracle output as produced.
- Keep shrunk divergence inputs as permanent regression cases.

### Ask First
- Changing the model or a statement after a human approved it (the approval becomes void).
- Changing priority values, plan order or wire behaviour to make a proof easier.

### Never
- Record a statement approval without an explicit user answer.
- Relax the oracle comparison or narrow a generator to hide a divergence.
- Add an `axiom`, or a `sorry` outside `Proofs/`.

## Open Questions

- Extending the oracle to the TypeScript client (same JSON Lines cases through the WASM build): revisit after Phase 2.
- Publishing the theorems in the protocol documentation: revisit after Phase 2.

## See Also

- [[082-protocol-core-formal-model/phase1-gate-report|Phase 1 gate report]]
- [[042-domain-crate-contract-and-value-objects/spec|042 value objects and paths]]
- [[044-domain-entities-events-priority-heuristic/spec|044 plan and framing]]
- [[046-json-reconstruction/spec|046 reconstruction]]
