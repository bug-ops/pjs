---
aliases:
  - Protocol Core Formal Model Plan
tags:
  - sdd
  - plan
  - formal-verification
  - lean
created: 2026-12-14
status: implemented
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[constitution]]"
---

# Technical Plan: Protocol Core Formal Model

> [!info] References
> **Spec**: [[082-protocol-core-formal-model/spec|spec]]. **Inputs**: the pilot plan "Lean verification in pjs" (Phase 0), the architect's design and the critic's review of it (two minor findings: non-empty chunks, per-file trace granularity).

Sections 1 to 12 cover Phase 1 (L0 oracle). Phase 2 (L1 statements) is described in [[#Phase 2: L1 Statements]].

## 1. Architecture

```mermaid
flowchart LR
  G[proptest generators] --> R[Rust code]
  G --> O[Lean oracle, JSON Lines]
  R --> C{equal?}
  O --> C
  M[formal/Pjs/Model] --> O
```

| Decision | Choice | Rationale | Alternatives rejected |
|---|---|---|---|
| Model shape | Structural model, declarative statements: `walk` over sorted keys plus a stable sort; statements use `lookup`, prefixes, `IsFrontier`, `List.Pairwise`/`Perm`/`Subperm` and never mention `walk` | Order and coverage stay theorems, not definitions | Declarative plan model |
| Objects | Sorted association list with unique keys | Protocol equality is Lean `=` | Maps with setoid equality |
| Numbers | Token strings; float iff it contains `.`, `e`, `E` | `Lean.Json` normalizes numbers, so numbers never travel as JSON numbers | Kind tag on numbers |
| Priority | Parameter `prio : Path -> Priority`; the oracle receives a table of `compute_priority` for every node | The heuristic is not modelled | `ValueShape` parameter in the model |
| Index bound | Model parameter `idxMax` | Covers 64-bit and wasm32 | Fixed 64-bit bound |
| Rust applier | `JsonReconstructor` | Public; `apply_patch` and `json_tree` are crate-private; `FramePatch` to `WirePatch::Set` conversion is lossless for finite numbers | Making internals public, a harness applier |
| CI Lean install | Release archive v4.36.0 checked by SHA-256 (since #971 the digest is in `.config/mise/mise.lock`) | No unpinned installer | `leanprover/lean-action` (pipes the elan script from `master`) |
| Toolchain | Lean v4.36.0, no Mathlib | Core `List.mergeSort`, `Pairwise`, `Perm` suffice | Mathlib |

## 2. Project Structure

```
formal/
├── lean-toolchain            leanprover/lean4:v4.36.0
├── lakefile.toml             lean_lib Pjs, lean_exe oracle
├── trace.yaml
├── Pjs.lean                  library root
├── Pjs/Model.lean            imports Model/*
├── Pjs/Model/{Json,Path,Patch,Plan,Order}.lean   (hashed)
├── Pjs/Spec/{Path,Plan,Order,Reconstruct}.lean   (Phase 2)
├── Pjs/Proofs/*.lean                             (Phase 2)
├── Oracle.lean               JSON Lines server
├── events/                   agent events and human decisions
└── scripts/                  vendored check-gate.sh, trace-check.py
crates/pjs-formal-tests/      publish = false, not in default-members, host only
├── src/lib.rs                tagged codec, conversions, non-ignored conversion proptest
└── tests/oracle_diff.rs      #[ignore] differential tests
.github/workflows/formal.yml  formal-build, formal-diff
```

## 3. Data Model

Tagged wire encoding, lossless in both directions:

```
["null"]  ["bool",b]  ["num","-0.0"]  ["str",s]  ["arr",[v..]]  ["obj",[[k,v]..]]   (keys sorted)
```

Paths are segment arrays (`"k"` or `n`). Errors are `{"err": kind, ...}`; parse errors carry only the class.

## 4. API Design (oracle ops)

`path_render`, `path_parse`, `apply_set`, `skeleton`, `plan`, `reconstruct`, `chunk`, `frames`. Contracts are in section 12.

## 5. Integration Points

| System | Direction | Notes |
|---|---|---|
| `pjs-domain` | read by harness | plan, skeleton, paths, `Stream` with a fixed clock |
| `pjson-rs` | read by harness | `JsonReconstructor` |
| CI (`ci.yml`) | new workflow `formal.yml` | path filter: `formal/**` and the traced modules; the conversion proptest runs in the normal `--lib` job |

## 6. Security

No network, no untrusted input at run time. GitHub Actions are pinned by commit SHA. The oracle runs only on generated inputs in CI and local runs. No cryptography is involved.

## 7. Testing Strategy

| Level | What |
|---|---|
| Unit (in CI `--lib`) | `JsonData -> Value -> tagged -> JsonData` is the identity under the model equality |
| Differential (`formal-diff`) | every oracle op against Rust; PR run with a moderate case count, nightly with several times more |
| Regression | every shrunk divergence is added to `REGRESSIONS` and recorded as `oracle_divergence_found` |

Generators: depth up to 8, `max_depth` in `{0..4, 64}`, plus dedicated cases deeper than 64 with `max_depth` above 64, keys including empty, `.`, `[`, `]`, `"`, `\`, controls, non-BMP, `id`/`ID`; `i64`/`u64` extremes, `-0.0`, `1e300`; priority overrides that force ties.

Differential command:

```bash
cargo test -p pjs-formal-tests --test oracle_diff -- --ignored
```

## 8. Performance Considerations

The #920 fix sorts object keys during the plan walk, which adds work proportional to key count per object. Compare `pjs-bench` before and after in that PR. CI needs a `.lake` cache; the case count is chosen from the measured time budget.

## 9. Rollout Plan

1. The tie-order fix (#920) as its own PR, before anything else depends on exact plan order. It must land before `formal-diff` becomes a required check.
2. Scaffold and model in Phase 1. `formal-build` runs `check-gate.sh --level L0` until statements are approved in Phase 2, because the L1 targets have no statements yet.
3. Phase 2 (done, see [[#Phase 2: L1 Statements]]): statements, witnesses and proof stubs, critic `spec_strength`, human approval, then `formal-build` without the level cap.

Go/no-go from Phase 1 to 2: the oracle is stable in CI, the model is clearly shorter than the Rust code, and every divergence is resolved.

## 10. Constitution Compliance

| Principle | Status | Notes |
|---|---|---|
| Type safety | Compliant | tagged codec maps to closed enums; harness crate inherits workspace lints |
| Testing | Compliant | differential tests are opt-in and separate |
| Simplicity | Compliant | one new crate (dev only), no Mathlib |
| Security | Compliant | no new production dependency |

## 11. Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Model drifts from code | high | `formal-diff` required for PRs touching traced modules |
| Model copies the code line by line | med | declarative statements; go/no-go criterion |
| Tie-order fix (#920) delayed | med | `plan` op diverges from day one; task T007 is blocked on T001 |
| Whole-file trace granularity | low | the Phase 2 to 3 gate was passed without moving code, see [[082-protocol-core-formal-model/spec#Known Risk|spec]] |
| `serde_json` `preserve_order` enabled by feature unification | low | the harness normalizes key order on encoding |

## 12. Contracts

Oracle ops are harness-internal; no public Rust API is added.

| Item | Preconditions | Postconditions | Undefined behaviour |
|---|---|---|---|
| `path_parse(t)` | any string | `ok` iff `JsonPath::from_str` succeeds, with equal segments; `idxMax = 2^64 - 1` | none |
| `path_render(p)` | indices `<= idxMax` | text equal to `JsonPath` `Display` | larger indices |
| `apply_set(s, p, v)` | well-formed values, finite numbers | equal state, or the same `PatchError` kind and payload with state unchanged | non-finite numbers |
| `skeleton(d, md)` | well-formed `d` | equal to `services::skeleton` | none |
| `plan(d, thr, md, table)` | `thr` in `1..=255`; table covers every node path | equal skeleton, ordered triples and `withheld` | a missing table entry is a protocol error |
| `reconstruct(plan inputs, order)` | `order` is a list of distinct patch indices (any subset, any order) | equal trajectory of states | repeated or out-of-range indices |
| `chunk(ps, m)` | `m >= 1` | equal chunks, each non-empty | `m = 0` (the domain commit path takes `NonZeroUsize`) |
| `frames(d, thr, m, table)` | `m >= 1`; table covers every node path | equal frame kinds, priorities and patch lists | a missing table entry is a protocol error |
| `pjs_formal_tests` encode | `JsonData`/`Value` with finite numbers | tagged value that decodes to an equal value | non-finite numbers |
| `pjs_formal_tests` decode | any JSON | `Ok` value or a typed error, never a panic | none |

## Deviations

Recorded during implementation; where they differ from sections 2, 5, 7 and 12, they apply.

| Deviation | As planned | As built |
|---|---|---|
| Harness test location | conversion proptest in `src/lib.rs`, run by the normal `--lib` job (sections 2, 5, 7) | tests in `crates/pjs-formal-tests/tests/`, run by a dedicated `ci.yml` step `cargo test -p pjs-formal-tests`; `--lib --bins` runs do not include them |
| Strict decode | `decode` returns `Ok` or a typed error (section 12) | `decode` also rejects non-canonical tagged input (number token or member order that would not re-encode identically) |
| CI layout (approved by the user, 2026-12-14) | new workflow `formal.yml` holds `formal-build` and `formal-diff` (sections 2, 5) | both jobs are in `ci.yml` under a `formal` changes filter and in `CI Success`; `formal.yml` is the nightly run only |
| `formal-diff` triggers | PRs and nightly (section 7) | `ci.yml`: pull requests and merge queue matching the filter, not push to `main`, 2048 cases; `formal.yml`: nightly, 20000 cases; `formal-build` also runs on push to `main`; both run on manual dispatch, neither on the weekly `ci.yml` schedule |
| Filter paths | `formal/**` and traced modules (section 5) | also the harness crate, other sources the oracle comparison depends on, manifests, lock file, toolchain, `.cargo`, the workflows, the setup actions and the four traced specs |
| Shared steps | not planned | composite actions `.github/actions/setup-lean` and `.github/actions/formal-diff`; since #971 Lean is installed by mise and the same tasks run locally ([[078-ci-pipeline/spec|spec 078]] FR-020) |

## Formal Requirements

| Id | Kind / target | Phase 1 (L0) | Phase 2 statements |
|---|---|---|---|
| FR-042-014 | algorithm / L2 | `path_render`, `path_parse` | renderParse: `wfIdx idxMax p -> parse idxMax (render p) = ok p`. parseRender: `parse idxMax t = ok p -> render p = t && wfIdx idxMax p` |
| FR-044-026 | invariant / L2 | `skeleton`, `plan` | coverage, nodup, withheld, admits over `IsFrontier` |
| FR-044-027 | invariant / L2 | `plan`, `chunk`, `frames` | pairwise order; flatten = patches, count `<= m`, every chunk non-empty, non-increasing priorities |
| FR-046-004 | algorithm / L0 | `apply_set` | none |
| FR-082-002 | invariant / L2 | `reconstruct` | full, projection, order (`Perm`), intermediate (`Subperm`) |
| FR-082-003 | invariant / L0 | `plan`, `reconstruct` plus harness assertions | none |

**Limit justification (6 > 3).** The four L1 requirements are the pilot's candidates 1 to 4. Each is crisp (round-trip law, frontier partition, total order, projection), pure, and expensive to get wrong: a wrong path, plan or order silently corrupts every peer's document. FR-046-004 is the applier that the reconstruction law depends on. FR-082-003 is candidate 5, approved at L0.

## Phase 2: L1 Statements

| Area | Statement files | Props | Witnesses |
|---|---|---|---|
| FR-042-014 | `Spec/Path.lean` | `renderParse`, `parseRender` | `renderParse_witness`, `parseRender_witness` |
| FR-044-026 | `Spec/Plan.lean` | `planCoverage`, `planNoDuplicates`, `planWithheld`, `planAdmits` | `planCoverage_witness`, `frontierDepth_witness`, `reconstructFull_witness`, `reconstructProjection_witness` |
| FR-044-027 | `Spec/Order.lean` | `patchOrder`, `segmentOrderTotal`, `pathOrderTotal`, `chunkPartition`, `chunkPriorities` | `chunk_witness`, `order_witness`, `reconstructProjection_witness` |
| FR-082-002 | `Spec/Reconstruct.lean` | `reconstructFull`, `reconstructProjection`, `reconstructOrder`, `reconstructIntermediate` | `reconstructFull_witness`, `reconstructProjection_witness` |

FR-046-004 and FR-082-003 stay at L0 and have no statement. The proofs (Phase 3) are in `formal/Pjs/Proofs/`.

| Decision | Choice |
|---|---|
| `Value` equality | stays `BEq` only (no deriving handler for `DecidableEq` on this nested type); statements use propositional `=` |
| Path order | `Segment.lt` and `pathLt` are removed from the model, which never used them; `Spec/Order.lean` states the order as `SegmentBefore` and `PathBefore` |
| UTF-8 key order | `SegmentBefore` compares `toUTF8` bytes; `String` `<`, used by the model, is defined as the same comparison in Lean 4.36, so no separate statement is needed |
| Sub-permutation | `SubPerm` is defined in `Spec/Reconstruct.lean` (core has no `List.Subperm`) |
| Well-formedness | every statement about a document assumes `d.wf` (FR-082-001) |
| Quantifiers | all `idxMax`, priority functions, thresholds and `maxDepth` are natural numbers, wider than the Rust types |

**Expected Phase 3 difficulty** (an estimate made before proving, kept for comparison; all 15 statements were later proved without Mathlib, see [[082-protocol-core-formal-model/phase1-gate-report|gate report]]):

| Difficulty | Statements | Why |
|---|---|---|
| hard | `renderParse`, `parseRender` | decimal round trip of indices, escape tables, `String` and `List Char` conversions |
| hard | `planCoverage`, `planNoDuplicates`, `reconstructIntermediate` | mutual induction over the nested value type; commutation of `Set` on incomparable paths |
| medium | `segmentOrderTotal`, `pathOrderTotal` | order lemmas for byte arrays; case analysis on lists |
| medium | `patchOrder`, `planAdmits`, `reconstructProjection` | `mergeSort` stability; pruning |
| easy once the above hold | `planWithheld`, `chunkPartition`, `chunkPriorities`, `reconstructFull`, `reconstructOrder` | list lemmas or corollaries |

The model is unchanged apart from the removal above and a doc comment; the oracle protocol is unchanged.

The user approved the 15 statements on 2026-12-14 (`formal/events/evt-2026-12-14T19-57-15Z-statements_approved.yaml`), accepting two limits: the direction of the path order rests on the definitions `SegmentBefore` and `PathBefore`, and `chunkPriorities` does not pin the value of a frame priority ("maximum of its patches" stays at L0).

**Go criteria from Phase 2 to 3** (pilot plan), as of 2026-12-14:

| Criterion | Status |
|---|---|
| Statements approved | met: 15 statements approved by the user |
| No open vacuity findings from the critic | met |
| Formalization produced at least one spec or code correction | met only over the formalization work as a whole: #920, found in Phase 1 and fixed by #931; Phase 2 itself found no code or spec defect |

**Decision: go**, by the user on 2026-12-14, who chose to run Phases 2, 3 and 4 (before the Phase 2 results) and then approved the statements. The user's statement review took about 6 minutes.

## Phase 4a: L3 Extraction

Delta: [[082-protocol-core-formal-model/changes/archive/2026-12-15-phase-4a-l3|Phase 4a delta]] (FR-082-004, trusted base, deviations 11 to 15). Issue #945.

### Gate from Phase 3 to 4

| Entry criterion (pilot plan) | Status when Phase 4 was started |
|---|---|
| A proof has survived a toolchain update | not met |
| A trial extraction has been run | not met when #945 was filed; run afterwards, during Phase 4 design (builds after rewriting `?`/`ok_or` into `match`) |

The entry criteria were not met and the user chose to proceed. The architect's last recommendation was **no-go** (stop after Phase 3 and record the trial extraction as the gate measurement), with the narrowed L3 as the fallback if L3 data was still wanted; the user took that fallback. The toolchain criterion is still not met.

**4b** (the proof of `set_refines`, #950) was chosen by the user after the benchmark gate (T026) and is done: 8 modules in `formal/Extracted/Proofs/`, about 937 lines against the estimate of 400 to 800, only kernel axioms. Statements, witnesses, trusted models and approvals are unchanged. `lean4checker` was not added in Phase 4b; the Mathlib `.olean` exposure stays as accepted risk tracked in #947. The `run_cmd` bypass is closed by build/verify isolation (#942); 4b must not rely on L3 being hostile-proof beyond the remaining risks listed in [[082-protocol-core-formal-model/spec#Known Risk|spec]] (#953, #954, #955, ephemeral GitHub-hosted runners, no protection for a local run).

### Architecture

```mermaid
flowchart LR
  R[pjson_rs::json_tree::set] -->|Charon, Aeneas| G[Generated]
  G --> S[Spec: setRefines]
  E[External: trusted models] --> G
  M[formal/Pjs/Model] --> S
  S --> P[Proofs: set_refines]
```

`formal/Extracted/` is a separate Lake package that requires `formal/` by path and the Aeneas library from the pinned release archive. `tools.toml` is the only source of the Aeneas tag, archive digests and nightly Rust version. The only production change is the body of `resolve_mut` and `set`; signatures, errors and behaviour are unchanged.

| Script | Role |
|---|---|
| `fetch-tools.sh` | download the pinned archive, verify SHA-256 before unpacking, fail if the asset is gone |
| `extract.sh` | reject `preserve_order`, extract, normalize `Source:` lines, fail on drift |
| `check-approval.sh` | L3 and L2 digests match the latest approval record; records are append-only; symlinks are rejected |
| `check-axioms.sh` | every L3 declaration uses kernel axioms only; `sorryAx` is rejected, `set_refines` included, and its type must be `setRefines` |
| `test-gates.sh` | negative tests: `approval` and `axioms` suites, each tampering rejected for its own reason |

### CI

- `formal-build` (`ci.yml`) also runs `check-approval.sh`, which needs full history and no Lean, then `test-gates.sh approval`; `formal-extract` runs `test-gates.sh axioms` after `check-axioms.sh`.
- `formal-extract` is a new pull request job under its own path filter and a nightly job in `formal.yml`; actions pinned by SHA, Mathlib not stored in `actions/cache`.
- The path filter covers sources only (user, 2026-12-14): `json_tree.rs`, `error.rs`, `json_path.rs`, `formal/Extracted/**`, `formal/Pjs/Model.lean`, `formal/Pjs/Model/**`, `formal/lean-toolchain` and the workflow and action files. `Cargo.lock` and manifests are left out; the nightly run covers dependency drift.

**First Linux run** (2026-12-14, pull request #951, run 49418296601): `formal-build` 32 s, `formal-diff` 2 min 36 s, `formal-extract` 6 min 48 s, all passed. The nightly `formal-extract` has not run yet.

### Benchmark gate

`client_apply_patches` groups `set_keys`, `merge_entries`, `append_values`, `append_str_chunks`, `client_apply_frame`, baseline on `main` against the branch with `--cfg pjs_bench`. A deviation above 5% counts only if it repeats; above 10% on a repeat is a stop condition. `simple_throughput` is a control.

**Result** (2026-12-14): passed. All 15 cases, 6 alternating rounds, minimum before and after within -2.3% to +1.6%; no repeated deviation above 5%, no stop condition. The user then chose to proceed with **4b**.

### Risks

| Risk | Mitigation |
|---|---|
| Aeneas exists only as nightlies and its API moves | tag and digests pinned; missing asset fails loudly |
| `Extracted` holds back a Lean bump | `formal/` leads, `Extracted` follows |
| Mathlib cache `.olean` not re-verified | accepted, see the delta Known Risk |
| Trusted models are wrong | human approval; small documented contracts, not the algorithm of the model |
| Rewrite regresses client patch application | benchmark gate |

## See Also

- [[082-protocol-core-formal-model/spec|spec]]
- [[082-protocol-core-formal-model/tasks|tasks]]
- [[MOC-specs]]
