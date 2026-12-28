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
  - formal/Extracted
related:
  - "[[constitution]]"
  - "[[042-domain-crate-contract-and-value-objects/spec]]"
  - "[[044-domain-entities-events-priority-heuristic/spec]]"
  - "[[046-json-reconstruction/spec]]"
  - "[[019-jsondata-nan-handling/spec]]"
verified: 2026-12-15
---

# Spec 082: Protocol Core Formal Model

[[constitution]] | [[MOC-specs]] | Plan: [[082-protocol-core-formal-model/plan|plan]] | Tasks: [[082-protocol-core-formal-model/tasks|tasks]]

> [!info] Scope
> Pilot of Lean 4 verification (experimental). This spec holds only what no other spec owns: the JSON value model and the cross-cutting reconstruction and limit properties. Path laws are FR-042-014, plan coverage is FR-044-026, patch order and chunking are FR-044-027, `Set` semantics are FR-046-004.

## Overview

**Problem.** The protocol's central promise, that the skeleton plus the patches give back the source document in any delivery order, is covered only by example and probe tests.

**Goal.** An executable Lean model is compared with the Rust code on generated inputs (L0), and theorem statements about the model are approved by a human (L1) and later proved (L2).

**Covered.** `services::plan_patches` and `services::skeleton` (used by HTTP through `Stream` and by the WASM bindings), HTTP frame framing (`Stream::chunk_patches_for_commit`, `commit_frame_plan`), and `Set` application through `JsonReconstructor`.

**Out of scope.** `PriorityStreamer::analyze` ([[045-priority-stream-planning/spec|045]]), the WebSocket planner, the TypeScript client (not part of this oracle; its conformance to `Set` is checked by the shared patch cases of [[073-js-client-core/spec|spec 073]]), WASM per-priority-level framing (the planner it uses is covered), the SIMD parser, transports, `Merge`/`Append`/`AppendStr`, and code extraction (L3) of anything but `json_tree::set` (FR-082-004).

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
- This is not `JsonData` `==` (FR-042-010), which treats `±0.0` as equal (NaN is unrepresentable in `JsonData`, #960).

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

### FR-082-004

**Refinement of the extracted `Set`** (L3, stated, approved and proved).

WHEN `pjson_rs::json_tree::set`, as extracted by Charon and Aeneas, runs on a `serde_json::Value` state and value related to well-formed model values THE SYSTEM SHALL terminate without panic and:

- on `Ok`, leave a state related to the result of the model `Set` (FR-046-004);
- on `Err`, return the model's error kind and payload and leave the state unchanged.

The claim holds relative to the trusted base below and only for builds without `serde_json/preserve_order`.

**Priority**: should
Status: proved (L3, Phase 4b, #950); statement, witnesses and trusted models approved by the user on 2026-12-14 (`formal/Extracted/approvals/evt-2026-12-14T23-00-49Z-l3_statements_approved.yaml`) and unchanged by the proof. Statement `setRefines` in `formal/Extracted/Spec/SetRefines.lean`; `set_refines` is proved in `formal/Extracted/Proofs/` (8 modules, about 937 lines) and `#print axioms` lists only `propext`, `Classical.choice` and `Quot.sound`; witnesses of both outcomes, in the model and in the extracted code, are proved in `formal/Extracted/Spec/Witnesses.lean`. Statement delivered by #951; the `formal-extract` job first ran on Linux there and passed (run 49418296601, 6 min 48 s), so the output extracted on macOS matches the Linux output.

No `Formal`/`Formal target` line and no `formal/trace.yaml` entry: the trace schema and `check-gate.sh` stop at L2.

Not covered: `apply_patch`, the reconstructor's patch loop, `Merge`/`Append`/`AppendStr`, path parsing, and any consumer of the reconstruction theorems of FR-082-002. The function is about 40 lines and the differential tests had found no divergence in it, so the expected defect yield is near zero; the value is pilot data on the cost of L3.

### Trusted base of FR-082-004

| Trusted | Content | Checked by |
|---|---|---|
| `External/TypesExternal.lean`, `External/FunsExternal.lean` | `serde_json::Map` (a `BTreeMap`) as an ordered finite map (`get_mut`, `insert`), `Number` as its token, `String` equality, byte order, clone and hash, `split_last` | human approval of the files; no proof compares them with Rust |
| Charon, Aeneas and the Aeneas Lean library | translation of MIR to Lean and the library's models of core types | nothing; release archive pinned by SHA-256 in `formal/Extracted/tools.toml` |
| Prebuilt Mathlib `.olean` files | downloaded from the Mathlib cache, not rechecked by the kernel | SHA-256 of the downloaded set, pinned on first use in `tools.toml` and checked by `scripts/fetch-mathlib.sh` before unpacking (#947) |
| No `preserve_order` | otherwise `Map` is an `IndexMap` and the key-order model is false | `scripts/extract.sh` checks the workspace feature graph; a downstream user's feature unification is not covered |

These models are definitions, not axioms, so `#print axioms` does not show them.

## Non-Functional Requirements

### NFR-COMPAT-082-001

`cargo build`, `wasm-pack` and publishing SHALL NOT require Lean. The differential tests are `#[ignore]` and run in their own CI job. Charon, Aeneas and Mathlib are used only by the `formal-extract` job; `formal-build` stays without Mathlib.

### NFR-MNT-082-001

The harness is one crate, `pjs-formal-tests` (`publish = false`), that compares the Rust code against the Lean oracle. No other crate depends on it.

### NFR-MNT-082-002

`formal/Extracted/Generated/` SHALL be regenerated from the production crate and differ only through a reviewed change: `scripts/extract.sh` fails on drift.

### NFR-SEC-082-001

The L3 statements (`Spec/`, `External/`) SHALL carry a human approval record under `formal/Extracted/approvals/`, bound to the digests of the L3 and the L2 statements and append-only, checked by `scripts/check-approval.sh` without Lean. Anything but a regular file (a symlink) in `approvals/`, `Spec/` or `External/` fails the check.

### NFR-SEC-082-002

`scripts/check-axioms.sh` SHALL check the traced theorems and everything they depend on strictly (kernel replay of the model, `Spec/`, `Generated/` and `External/` modules and then of the exported proofs, axiom walk): kernel axioms only; `sorryAx` is rejected everywhere, `set_refines` included, now that it is proved; the verifier has no `allow-sorry` request line (removed in #958, a request containing one fails with `malformed request line`, checked by `scripts/test-gate.sh`). It SHALL also fail unless the type of `set_refines` is the term `setRefines`. Declarations in `Proofs/` that no traced theorem uses are scanned best effort (text scan), because under a hostile build the export decides what is exported (user-approved narrowing, #942). `scripts/test-gates.sh` SHALL check on a throwaway copy that `check-approval.sh` and `check-axioms.sh` reject each tampering for its own reason: `test-gates.sh approval` runs in `formal-test`, `test-gates.sh axioms` in `formal-extract-test`.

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
11. Extraction of the existing code on `serde_json::Value`, not a reconstruction core over an own JSON tree type. Departs from: #945 scope, pilot plan Phase 4. Approval: user, 2026-12-14. An own tree would change the public `JsonReconstructor::current_state` or materialize a value per call, and a sorted `Vec` was about 2x slower than `BTreeMap` at 10000 keys.
12. Mathlib in CI, only in the separate `formal-extract` job. Departs from: pilot plan, "no Mathlib". Approval: user, 2026-12-14.
13. `formal-extract` also runs on pull requests (path filter), not only nightly. Departs from: #945 scope. Approval: user, 2026-12-14, with a path filter of sources only; dependency and manifest drift is left to the nightly run.
14. Hand-written `External/`, `Spec/`, `Proofs/` under `formal/Extracted/`; only `Generated/` is tool output. Departs from: pilot plan, generated directory is not edited by hand. Approval: architect.
15. L3 approval records and `check-approval.sh`, local to this repository. Departs from: no L3 support in the lean-verify workflow. Approval: user, 2026-12-14.

## Formalization Limit

Six requirements are tagged `Formal` across four specs against the usual limit of three; the justification is in [[082-protocol-core-formal-model/plan#Formal Requirements|plan]].

## Known Risk

Trace modules are whole files. From Phase 3 on, any change to `entities/stream.rs` or `stream/patch.rs` needs a green formal gate, although only chunking, `commit_frame_plan` and `Set` are traced. Accepted for Phase 0. The Phase 2 to 3 gate was to revisit it (move `chunk_patches_for_commit` into a small module or accept the wider gate); the user's decision there was go (2026-12-14: run Phases 2 to 4, statements approved). The code was not moved, so the wider gate applies.

Known limits of the formal gate:

- Build-time code in proof modules (syntax extensions, `run_cmd`, `#eval`; #942) no longer decides a verdict: proof modules are built only in the untrusted `formal-build` / `formal-extract` jobs and the verify jobs replay their export with the kernel ([[078-ci-pipeline/changes/archive/2026-12-15-formal-gate-isolation|delta]]). What remains, stated plainly:
  - A pull request can change `ci.yml` and the gate scripts themselves; requiring the gate workflow from `main` through a ruleset is tracked in #953.
  - The vendored scripts in `formal/scripts/` diverge from the `lean-verify` plugin and a refresh would revert fixes (#954).
  - `implemented_by` and `extern` on a declaration of the model or statements are read from the built environment by `formal-verify`, so one that a macro attaches is rejected too (#955). Exempt is the `T.ctorIdx` override that the compiler adds itself, recognised by its definition and its implementation. `Oracle.lean` and the proof modules are outside the sealed build and are still scanned textually only.
  - `formal-verify` also requires every declaration of the model or statements, traced or not, to depend on kernel axioms only, so a macro-generated axiom behind `@[csimp]` is rejected (#1059).
  - `formal-verify` replays the model and statement modules in the kernel, on top of their dependencies, before the exported proofs, so a declaration that code adds there without a check, for example under `debug.skipKernelTC`, is rejected (#1065). The replay skips unsafe and partial constants, which no safe constant can use. A `csimp` rule could still bring one into the compiled oracle, so an unsafe or partial declaration of the model or statements that states `@f = @g` is rejected, which covers a `local` rule that no `.olean` keeps, and every stored rule of these modules has to be stated by a safe theorem. `scripts/test-gate.sh` plants each case.
  - Known limit: code in a model or statement module still runs in the sealed build on the verify runner, so a hostile one can forge the verdict, for example by rewriting the gate scripts before they run. The replay catches a declaration that was not checked, not such code. Adding it edits a model or statement module, which voids the approval of the statements until a human gives it again.
  - Known limit: the gate rejects only the compiler substitutions named above (`implemented_by`, `extern`, `csimp`). It does not establish in general that the compiled oracle runs the definitions that the proofs are about: a `local` `csimp` entry that a metaprogram adds, for example, is not stored and cannot be checked.
  - The runners are assumed to be GitHub-hosted and ephemeral; a reused self-hosted runner removes the boundary between build and verify.
  - A local run gives no protection: `check-gate.sh` without a subcommand builds and verifies on one machine.
  - `exceptions.native_decide` is not supported (the verify job never runs proof code).
- A hashed reconstruction witness unfolds a Lean core internal, so a toolchain bump may force a new approval although no statement changes (#943).

Limits of the L3 extraction:

- `formal/Extracted/lean-toolchain` must equal `formal/lean-toolchain`, so L2 and L3 are tied to the Lean version of an Aeneas nightly. `formal/` leads and `Extracted` follows.
- `json_tree::{resolve_mut, set}` use nested `match` instead of `?`/`ok_or` because Aeneas cannot model these on `Result<&mut T, E>` (#946).
- The kernel does not recheck the prebuilt Mathlib `.olean` files, and `cache.mathlib.org` is authenticated by a classical certificate signature only (no post-quantum protection). `scripts/fetch-mathlib.sh` therefore unpacks them only if the downloaded set has the SHA-256 pinned in `tools.toml`, a check that does not depend on TLS (#947). The pin is trust on first use: it says that the files did not change since it was taken, not that they were right then. It is renewed only with a new Mathlib revision. A runner whose `curl` is older than 7.84 would make the cache tool download a static `curl` checked by TLS only; the hosted Ubuntu runners have a newer one. The dated extraction nightly is pinned too: `scripts/fetch-tools.sh` compares the whole channel manifest with `rust_manifest_sha256` before anything is installed, replaces an installed toolchain of that name, and lets `rustup` install from a local mirror that serves this manifest, so every archive is checked against it. A check of the installed manifest does not suffice: `rustup` runs the new compiler while installing it. The other Rust toolchains of CI and release are not pinned by digest (#978, `pqc`). `formal-extract` is still exposed through them: it installs the unpinned `1.100` before `fetch-tools.sh` on the same runner.
- The `sorry_count` of the L2 gate event counts only the files whose module is reachable from the package (`reachable_modules`), so a stray `sorry` under `Extracted/` is not counted (#948). `scripts/test-gate.sh` plants such a file and expects `sorry_count 0`.
- The `run_cmd` bypass of `check-axioms.sh` (`set_refines : True` passing) is closed by the same isolation: `formal-extract` builds and exports, `formal-extract-verify` replays on a fresh runner. The remaining risks of the L2 list above apply to L3 too.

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

- Extending the oracle to the TypeScript client (same JSON Lines cases through the WASM build): revisit after Phase 2. `Set` itself is compared between the Rust and TypeScript appliers by the shared cases of [[073-js-client-core/spec|spec 073]].
- Publishing the theorems in the protocol documentation: revisit after Phase 2.

## See Also

- [[082-protocol-core-formal-model/phase1-gate-report|Phase 1 gate report]]
- [[042-domain-crate-contract-and-value-objects/spec|042 value objects and paths]]
- [[044-domain-entities-events-priority-heuristic/spec|044 plan and framing]]
- [[046-json-reconstruction/spec|046 reconstruction]]
