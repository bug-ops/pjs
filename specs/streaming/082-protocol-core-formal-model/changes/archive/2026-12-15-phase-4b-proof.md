---
aliases:
  - Phase 4b Proof Delta
tags:
  - sdd
  - delta
  - formal-verification
  - lean
created: 2026-12-15
status: merged
issue: 950
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[082-protocol-core-formal-model/plan]]"
  - "[[082-protocol-core-formal-model/tasks]]"
---

# Delta: Phase 4b, Proof of `set_refines`

> [!note] Merged
> Applied to [[082-protocol-core-formal-model/spec|spec]], plan, tasks and the MOC on 2026-12-15.

## MODIFIED

### FR-082-004

- Heading: "(L3, stated and approved, not proved)" becomes "(L3, stated, approved and proved)".
- Status: `set_refines` is proved in `formal/Extracted/Proofs/` (8 modules, about 937 lines); only `propext`, `Classical.choice`, `Quot.sound`. Statement, witnesses, trusted models and approvals are unchanged.

### NFR-SEC-082-002

- Old: kernel axioms only, plus `sorryAx` for `set_refines` and its auxiliaries while it is not proved.
- New: kernel axioms only; `sorryAx` is rejected everywhere. The type of `set_refines` must still be `setRefines`.

### Trusted base, prebuilt Mathlib `.olean` files

- Old: "`lean4checker` is a candidate for 4b".
- New: `lean4checker` was not added in Phase 4b; the exposure stays as accepted risk tracked in #947.

### Known risk, `sorry_count`

- Old: the L2 gate event counts the L3 `sorry` (#948).
- New: the count is 0 with the proof; the cause (the scan sums every `.lean` file under `formal/`, `Extracted/` included) remains, so #948 stays open for the counting design.

## ADDED

- T031 (proof), T032 (strict `check-axioms.sh` and `test-gates.sh`), T033 (this delta).

## Deviations

- The proof is about 937 lines against the 400 to 800 estimate; all of it is in scope.
- Scope extension approved by the lead: `check-axioms.sh` and `test-gates.sh` changed together with the proof.
