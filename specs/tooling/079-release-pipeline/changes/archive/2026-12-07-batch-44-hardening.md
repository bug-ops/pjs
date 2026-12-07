---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[079-release-pipeline/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #822, #832. Merged on 2026-12-07 into [[079-release-pipeline/spec|spec]].

## ADDED
- FR-010 Every published crate and npm package ships `LICENSE-MIT` and `LICENSE-APACHE` (crates through per-crate symlinks).

## MODIFIED
- FR-005. The job copies both license files into `crates/pjs-js-client` before publishing, and the version metadata rewrite runs before `npm run build`.

## Deviations
none.
