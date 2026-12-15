---
aliases:
  - Phase 1 Gate Report
tags:
  - sdd
  - formal-verification
  - lean
  - report
created: 2026-12-14
status: draft
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[082-protocol-core-formal-model/plan]]"
  - "[[082-protocol-core-formal-model/tasks]]"
---

# Phase 1 Gate Report: Protocol Core Formal Model

[[082-protocol-core-formal-model/spec|spec]] | [[082-protocol-core-formal-model/plan|plan]] | [[082-protocol-core-formal-model/tasks|tasks]]

> [!info] Scope
> Phase 1 is L0 only: an executable Lean model compared with the Rust code. No theorem is stated or proved, and no statement approval exists.

## Gate Output

`bash formal/scripts/check-gate.sh --level L0`, local run on branch `feat/issue-927/formal-ci`, exit 0:

```
proof_checked: 6 requirements, 0 checks, 0 proved, sorry_count 0
```

## Oracle Results

| Run (local, 2026-12-14) | Result | Time |
|---|---|---|
| `PROPTEST_CASES=2048` | 12 passed, 0 divergences | 12.5 s; 10.4 s on rerun |
| `PROPTEST_CASES=20000` (per op) | 12 passed, 0 divergences | 110 s; 103 s on rerun |

No `oracle_divergence_found` event exists under `formal/events/`.

## CI

`formal-build` and `formal-diff` are jobs of `ci.yml` under the `formal` changes filter and part of `CI Success`, so both are required; `formal.yml` runs only the nightly differential (user decision, 2026-12-14).

| Job | Observed |
|---|---|
| `formal-build`, earlier `formal.yml` layout | success in 30 s (PR #936), 28 s (PR #934), 27 s (push to `main`) |
| `formal-build` in `ci.yml` (run 49360953482, PR #937) | success, 25 s; `proof_checked: 6 requirements, 0 checks, 0 proved, sorry_count 0` |
| `formal-diff` in `ci.yml` (same run) | success, 2 min 24 s; cold test build 1 min 09 s; 12 oracle tests at 2048 cases in 22 s |
| `CI Success` (same run) | success |
| nightly `formal-diff` in `formal.yml` (run 49373888814, dispatched by hand on `main`) | success, `PROPTEST_CASES=20000`; 12 oracle tests passed in 251.86 s; job 6 min 21 s of a 30 min timeout |

## Harness Defects Found by Review

All fixed before this report.

| Defect | Effect |
|---|---|
| Escape rows `\b` and `\f` were never generated | a model without them passed 20000 cases |
| `decode` accepted non-canonical input | different tagged values decoded to the same value |
| A dead oracle process panicked inside the property | reported as a Rust/model divergence with a wrong minimal input |
| Coverage requirements depended on the random seed | a run at 64 or 128 cases could fail on an unreached branch; now met by fixed witnesses |

## Repository Issues Filed During the Formal Work

Found by the model work or by its reviews.

| Issue | Subject | State on 2026-12-14 |
|---|---|---|
| #920 | equal-priority patches ordered by `HashMap` iteration | closed by #931 |
| #921 | `JsonData` `Eq` and `Hash` disagree | fixed in the working tree by canonical float bits for `Eq` and `Hash`; the Lean gate runs in CI |
| #922 | `JsonData` `Display` does not escape strings and keys | fixed in the working tree by escaping through `serde_json`; the Lean gate runs in CI |
| #923 | `create_patch_frames` with `max_frames` 0 drops every patch | fixed in the working tree by `NonZeroUsize` (`max_frames` zero is unrepresentable); the Lean gate runs in CI |
| #924 | `PriorityStreamer` keeps its own skeleton transform | open |
| #925 | TypeScript `JsonReconstructor` differs from the Rust applier | open |
| #928 | labeler and Dependabot auto-merge workflows fail at startup | open |
| #930 | key sort cost on wide objects, introduced by the #920 fix | open |
| #932 | post-quantum gap: `github.com` downloads use classical key exchange | open |
| #933 | test and bench files suppress `expect_used`/`unwrap_used` file-wide | open |

## Size and Cost

| Item | Lines |
|---|---|
| Lean models (`formal/Pjs/Model/`) | 420 |
| `formal/Oracle.lean` | 211 |
| Harness (`crates/pjs-formal-tests`, Rust, tests included) | about 2100 |

- `Path.lean` is 106 non-blank, non-comment lines against about 103 such lines of `Display`/`FromStr` in `json_path.rs`: the path model is not shorter.
- Non-blank, non-comment lines, approximate: `Patch.lean` 43 against 44 in `json_tree.rs`; `Order.lean` and `Plan.lean` 102 against 152 in `skeleton.rs` and `patch_plan.rs`, plus the chunking and framing in `entities/stream.rs`.
- Wall time for PRs (a) to (c): about 2 h on 2026-12-14, excluding Phase 0 and T001 (figure from the team lead).
- Token cost: not measured.

## Open Items for Phase 2

The first two items were decided in Phase 2, see [[082-protocol-core-formal-model/plan|plan]].

- `Value` derives `BEq`, not `DecidableEq`; to be decided before statements about values (comment on #927).
- `pathLt` and `Segment.lt` are unused at L0. The FR-044-027 order is asserted on Rust output by the harness (`check_patch_order_and_admission`), not through the model's definition.
- The nightly run with 20000 cases was observed once, dispatched by hand (run 49373888814, #938); no scheduled run is recorded here.

## Assessment

> [!note] Assessment, not a measured fact
> Against the go/no-go criteria of [[082-protocol-core-formal-model/plan|plan]] section 9: "every divergence is resolved" holds (none found); "the model is clearly shorter than the Rust code" holds only in part (not for paths, about equal for `Set`); "the oracle is stable in CI" rests on one passing `formal-diff` run, which does not show stability.

## Phases 2 and 3

L1 statements were approved and then proved (L2). Local run of `bash formal/scripts/check-gate.sh`, requirements at their trace targets:

```
proof_checked: 6 requirements, 26 checks, 26 proved, sorry_count 0
```

| Area | Proof lines (lemma files included) | Agent time, as reported by the developer |
|---|---|---|
| Paths | 408 | about 80 s |
| Order | 321 | about 1 min |
| Plan and reconstruction | 1143 | about 5 min |

The three ran in parallel. No statement turned out false, and proving found no spec or code defect. Token cost: not measured. The CI run at `L2` has not been observed.

## See Also

- [[082-protocol-core-formal-model/spec|spec]]
- [[082-protocol-core-formal-model/tasks|tasks]]
- [[MOC-specs]]
