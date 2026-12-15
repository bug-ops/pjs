---
aliases:
  - Formal Gate Isolation Delta
tags:
  - sdd
  - delta
  - formal-verification
  - lean
created: 2026-12-15
status: merged
issue: 942
related:
  - "[[082-protocol-core-formal-model/spec]]"
  - "[[082-protocol-core-formal-model/plan]]"
  - "[[078-ci-pipeline/changes/archive/2026-12-15-formal-gate-isolation]]"
---

# Delta: build and verify isolation of the proof gate (#942)

> [!note] Merged
> Applied to [[082-protocol-core-formal-model/spec|spec]] and [[082-protocol-core-formal-model/plan|plan]] on 2026-12-15. The CI side is in the delta of spec 078. No task of `tasks.md` is completed by this change.

## MODIFIED

### NFR-SEC-082-002

Old: `scripts/check-axioms.sh` SHALL check the axioms of every declaration of `Generated/`, `External/`, `Spec/` and `Proofs/`, used by a theorem or not.

New (narrowing approved by the user): the traced theorems and everything they depend on are checked strictly, by kernel replay and an axiom walk. Declarations in `Proofs/` that no traced theorem uses are scanned best effort (text scan), because under a hostile build the export decides what is exported. The type check of `set_refines` and the `test-gates.sh` split are unchanged.

### Known Risk (spec) and Phase 4b note (plan)

Old: a proof module that extends Lean syntax (#942) and a `run_cmd` macro in `Extracted/Proofs/` could make the gates report an unproved theorem as proved; both had to be closed before 4b.

New: closed for code in proof modules. Proof modules are built only in the untrusted job; the verify job builds the sealed statement modules, parses the exported proofs with the Lean `leanexport` parser and replays the new constants with the kernel, so `run_cmd`, syntax extensions and build-time `#eval` in proof modules cannot change a verdict. Remaining risks are listed in the spec. Phase 4b must not rely on L3 being hostile-proof beyond them.

## ADDED

- `exceptions.native_decide` in `formal/trace.yaml` is no longer supported: `trace-check.py validate` rejects a non-empty list with a clear message, because the verify job never runs proof code.
- The gate scripts under `formal/scripts/` are no longer byte copies of the `lean-verify` plugin (#954).

## See Also

- [[082-protocol-core-formal-model/spec|spec 082]]
