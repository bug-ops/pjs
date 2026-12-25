---
aliases:
  - CI Gates and Pins Delta
tags:
  - sdd
  - delta
  - ci
created: 2026-12-25
status: merged
issue: 777
related:
  - "[[078-ci-pipeline/spec]]"
  - "[[decisions/adr-002-instruction-count-bench-gate]]"
---

# Delta: integration tests, automation triggers, bench gate, Mathlib pin

> [!note] Merged
> Applied to [[078-ci-pipeline/spec|spec 078]] on 2026-12-25. The hosted behaviour is first observed on the pull request that carries this change.

## MODIFIED

- FR-004: the macOS and Windows `system` legs add `--tests` (#908).
- FR-014 and NFR-SEC-001: `dependabot-automerge` and `labeler` use `pull_request` instead of `pull_request_target`, which repository policy blocks; auto-merge gets a `guard` job that skips PRs changing the workflow itself; `labeler` skips Dependabot PRs (#928). Approved by the user.
- FR-018, FR-011, Agent Boundaries: `bench-instructions` is gating at 5% and part of `ci-success`; base and head build apart (#777). Replaces the report-only exception of #736. New exception, approved by the user: the base build step alone caps warnings (`--cap-lints=warn`, `CARGO_BUILD_WARNINGS=allow`). The old text also named a step that added the bench to a base lacking it; the workflow no longer had it.
- FR-019: Mathlib is fetched through `fetch-mathlib.sh` with a pinned digest, and `formal-test` runs `test-gates.sh mathlib` and `rustup` (#947).

## See Also

- [[078-ci-pipeline/spec|spec 078]]
