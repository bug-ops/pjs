---
aliases:
  - Formal Gate Isolation Delta
tags:
  - sdd
  - delta
  - ci
created: 2026-12-15
status: merged
issue: 942
related:
  - "[[078-ci-pipeline/spec]]"
  - "[[082-protocol-core-formal-model/changes/archive/2026-12-15-formal-gate-isolation]]"
---

# Delta: build and verify jobs of the formal gate

> [!note] Merged
> Applied to [[078-ci-pipeline/spec|spec 078]] on 2026-12-15 (#942). Not yet run on Linux: the first run of the new jobs is on the pull request of #942.

## MODIFIED

### FR-011

Old: the list of FR-011 ended `... js-client-test, changes, formal-build, formal-diff, formal-extract finished failure or cancelled; skipped counts as pass.`

New: the list is `... js-client-test, changes, formal-build, formal-test, formal-verify, formal-diff, formal-extract, formal-extract-test, formal-extract-verify finished failure or cancelled; skipped counts as pass.` In addition `ci-success` shall fail when `formal-build` succeeded and `formal-verify` did not, or `formal-extract` succeeded and `formal-extract-verify` did not (a cancelled or skipped verify job is otherwise accepted by the per-job check). The verdict of the formal gate is `ci-success`; the conclusion of a build job and the uploaded artifacts are not a verdict.
Status: done.

### FR-019

Old: `formal-build` ran the proof gate and the approval check; `formal-extract` ran the whole L3 check in one job.

New: the gate is split by trust.

- `formal-build` (untrusted: it elaborates project proof code, so nothing it reports is a verdict): `check-gate.sh build` runs `lake build` and `formal/scripts/Export.lean`, which writes the proofs as one `leanexport` NDJSON file (artifact `formal-proofs`, 1 day).
- `formal-test`: `lake build`, `formal/scripts/test-gate.sh` (the gate rejects cheating proof modules) and `test-gates.sh approval`.
- `formal-verify` (verdict job, fresh runner, no cache, `needs: formal-build`, also runs after a failed build, where the missing export ends in a `proof_failed` event): checks that the path filter covers the trace, runs `formal/scripts/check-isolation.py` (the verify jobs run on `ubuntu-*`, use no `actions/cache` and no output of a build job), then `check-gate.sh verify` on the downloaded export, then `check-approval.sh` against the base of the event.
- `formal-extract` (untrusted): as before, up to `lake build` of L3, then exports the L3 proofs.
- `formal-extract-test`: the L3 regression tests (`test-gates.sh axioms`). It repeats the L3 setup, including the Mathlib download (about 7 GB, no `actions/cache`).
- `formal-extract-verify` (verdict job, fresh runner, no cache, `needs: formal-extract`, `fetch-depth: 0`, `base` input): `check-axioms.sh verify` on the export plus the approval check of both levels.

The verify jobs build only the statement modules from a sealed copy (`seal.sh`; no `Proofs/`), parse the export with the Lean `leanexport` parser and replay only the constants absent from their own environment with the kernel; the type, axiom and scan rules run on that result. `formal.yml` runs `formal-diff`, `formal-extract`, `formal-extract-test` and `formal-extract-verify` nightly and on manual dispatch.
Status: implemented locally (`test-gate.sh` 17 cases, `test-gates.sh axioms` and `approval`, `check-isolation.py`). The Linux run of the new job graph is pending; a throwaway pull request whose `formal-verify` must fail is still to be run once.

### Non-Functional Requirements and Data Model

NFR-PERF-001: add `formal-test` 30 min, `formal-verify` 30 min, `formal-extract-test` 60 min, `formal-extract-verify` 60 min. Job graph: `changes` -> {`miri`, `formal-build`, `formal-test`, `formal-diff`, `formal-extract`, `formal-extract-test`}; `formal-build` -> `formal-verify`; `formal-extract` -> `formal-extract-verify`.

## See Also

- [[078-ci-pipeline/spec|spec 078]]
