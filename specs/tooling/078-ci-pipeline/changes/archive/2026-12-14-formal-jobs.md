---
aliases:
  - Formal model CI jobs
tags:
  - sdd
  - delta
  - ci
created: 2026-12-14
status: merged
related:
  - "[[078-ci-pipeline/spec]]"
  - "[[082-protocol-core-formal-model/spec]]"
---

# Delta: formal model CI jobs (spec 078)

## ADDED

### FR-019 Formal model jobs
Job `formal-build` shall run the Lean proof gate (`check-gate.sh --level L0`) when `formal` changed (pull_request, merge_group, push) and on manual dispatch. Job `formal-diff` shall run the differential tests of [[082-protocol-core-formal-model/spec|spec 082]] with 2048 cases when `formal` changed on pull_request or merge_group, and on manual dispatch. Neither runs on the weekly schedule. `formal.yml` shall run the differential tests nightly (`23 2 * * *`) with 20000 cases through the same composite action `.github/actions/formal-diff`; both install Lean through `.github/actions/setup-lean`.
Status: implemented; not yet run on GitHub.

## MODIFIED

### FR-002

Old: "and `js` (`crates/pjs-js-client/**`, workflow). Downstream jobs run when their output is true, or on push, schedule or manual dispatch."

New: ", `js` (`crates/pjs-js-client/**`, workflow) and `formal` (`formal/**`, the harness crate, the sources and specs the oracle comparison depends on, manifests, toolchain, `.cargo`, the workflows and setup actions). Downstream jobs run when their output is true, or on push, schedule or manual dispatch; the formal jobs follow FR-019."

### FR-011

Old: "security-osv, security-deny, js-client-test finished `failure`"

New: "security-osv, security-deny, js-client-test, changes, formal-build, formal-diff finished `failure`"

## Deviations

The jobs were planned in a separate `formal.yml` (spec 082 plan); the user approved moving them into `ci.yml` on 2026-12-14.
