---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[078-ci-pipeline/spec|spec]]"
---

# Delta: mise-tool-pins

Merged into [[078-ci-pipeline/spec|spec]] on 2026-12-28 (#971).

## ADDED
- FR-020: tool versions and checksums in `.config/mise`, `setup-mise` and `tool-pins` actions, `check-pins.sh`, local `mise run` tasks.

## MODIFIED
- FR-002: was: filters without tool configuration. Now: every output except `bench` includes `.config/mise/**` and `setup-mise`; `rust` and `wasm` also `tool-pins`.
- FR-012: was: `NIGHTLY_TOOLCHAIN` only in `ci.yml`. Now: repeated in the mise config and compared by `check-pins.sh`.
- FR-019: was: verify jobs use no `actions/cache` and no build output; `formal-extract` ran the scripts step by step. Now: verify jobs also allow `jdx/mise-action` only with `cache: false` and spell out no `mise` command; `formal-extract` and `formal-diff` call mise tasks; Lean comes from the locked release asset, `fy` replaces the pip-installed `fastyaml-rs`.

## REMOVED
- Open question: tool pins in the workflow `env:` block (#744).

## Deviations
- From the proposal of #971: no uv project (`trace-check.py` uses `fy`); `release.yml` keeps `taiki-e/install-action` and `setup-node`, fed by `tool-pins`, so jobs with `id-token: write` gain no third-party action; verify jobs call the scripts directly.
