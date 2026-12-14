---
aliases:
  - Uncapped Formal Gate Delta
tags:
  - sdd
  - delta
  - ci
created: 2026-12-14
status: merged
related:
  - "[[078-ci-pipeline/spec]]"
---

# Delta: formal gate without the level cap

The L1 statements of [[082-protocol-core-formal-model/spec|spec 082]] are approved, so `formal-build` no longer caps the gate at L0 (#939).

## MODIFIED

### FR-019

Old:

Job `formal-build` shall fail when a `crates/` or `specs/` path listed in `formal/trace.yaml` is missing from the `formal` filter, and shall run the Lean proof gate (`check-gate.sh --level L0`) when `formal` changed (pull_request, merge_group, push) and on manual dispatch. Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch. Neither runs on the weekly schedule. `formal.yml` shall run the differential tests nightly (`23 2 * * *`) and on manual dispatch (`workflow_dispatch`) with 20000 cases through the same composite action `.github/actions/formal-diff`; both install Lean through `.github/actions/setup-lean`.
Status: implemented. Both `ci.yml` jobs passed on a pull request (run 49360953482: `formal-build` 25 s, `formal-diff` 2 min 24 s); `formal.yml` has not run (#938).

New:

Job `formal-build` shall fail when a `crates/` or `specs/` path listed in `formal/trace.yaml` is missing from the `formal` filter, and shall run the Lean proof gate (`check-gate.sh`, each requirement at its target level, statement approval required) when `formal` changed (pull_request, merge_group, push) and on manual dispatch. Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch. Neither runs on the weekly schedule. `formal.yml` shall run the differential tests nightly (`23 2 * * *`) and on manual dispatch (`workflow_dispatch`) with 20000 cases through the same composite action `.github/actions/formal-diff`; both install Lean through `.github/actions/setup-lean`.
Status: implemented. Both `ci.yml` jobs passed on a pull request (run 49360953482: `formal-build` 25 s, `formal-diff` 2 min 24 s); `formal.yml` passed once, dispatched by hand on `main` (run 49373888814, 20000 cases, 6 min 21 s; #938).
