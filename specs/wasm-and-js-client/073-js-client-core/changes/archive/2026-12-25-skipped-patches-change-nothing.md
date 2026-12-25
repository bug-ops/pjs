---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
---

# Delta: skipped-patches-change-nothing

Issue #925. Merged on 2026-12-25 into [[073-js-client-core/spec|spec]].

## ADDED
- FR-009. A patch counted in `skippedPatches` leaves the state unchanged. Table of accepted differences from the Rust applier, checked by the shared cases of `crates/pjs-core/tests/fixtures/patch_conformance.jsonl`.

## MODIFIED
- FR-009. Was: missing intermediate object keys followed by a key were created by every operation, also by one that was then skipped. Now: only `set` creates parents; a `delete` below a missing parent is skipped instead of counted as applied.
- Edge cases. Was: root `append` listed as always skipped. Now: it applies to an array root.
