---
tags:
  - sdd
  - delta
created: 2026-12-06
status: open
related:
  - "[[079-release-pipeline/spec|spec]]"
---

# Delta: publish-exclude-warnings-env

Issues #787 and #795. Open until the batch PR merges.

## MODIFIED
- FR-003: before `cargo publish`, a pre-step builds the `--exclude` list from the crates.io sparse index (crates whose workspace version is already published) and skips the step when every publishable crate is published. The command is `cargo publish --workspace --locked --exclude ...`, so a re-run after a partial publish no longer fails on an existing version.
- FR-002: the release gates use `CARGO_BUILD_WARNINGS=deny` in place of `RUSTFLAGS="-D warnings"`.
- FR-007: re-run behaviour for crates now relies on the exclude list instead of only `ignore-unpublished-changes`.

## REMOVED
- Open Question on the re-run after a partial publish (domain published, core failed) once the exclude pre-step is verified on the next release.

## Deviations
none yet.
