---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[079-release-pipeline/spec|spec]]"
---

# Delta: publish-exclude-warnings-env

Issues #787 and #795. Merged into [[079-release-pipeline/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-003: before `cargo publish`, a pre-step builds the `--exclude` list from the crates.io sparse index (crates whose workspace version is already published) and skips the step when every publishable crate is published. The command is `cargo publish --workspace --locked --exclude ...`, so a re-run after a partial publish no longer fails on an existing version.
- FR-003: the pre-step is fail-closed: HTTP 200 with a matching `vers` excludes the crate, 404 leaves it pending, any other status fails the step.
- FR-002: the release workflow sets `CARGO_BUILD_WARNINGS: deny` in place of `RUSTFLAGS="-D warnings"`.
- FR-007: re-run behaviour for crates now relies on the exclude list instead of only `ignore-unpublished-changes`.

## REMOVED
- Open Question on the re-run after a partial publish (domain published, core failed) once the exclude pre-step is verified on the next release.

## Deviations
none.
