---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[076-fuzz-targets/spec|spec]]"
---

# Delta: explore-all-targets

Merged into [[076-fuzz-targets/spec|spec]] on 2026-12-27 (#1017).

## MODIFIED
- FR-008: `fuzz-explore` runs every target and fails at the end.
- FR-010: the cap of `client_apply_patches` is at least 2; seed `below_empty_state_cap` is the regression case.
