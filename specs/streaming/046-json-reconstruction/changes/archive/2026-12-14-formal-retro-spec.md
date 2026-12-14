---
tags:
  - sdd
  - delta
created: 2026-12-14
status: merged
related:
  - "[[046-json-reconstruction/spec|spec]]"
  - "[[082-protocol-core-formal-model/spec]]"
---

# Delta: formal-retro-spec

Retro-specification for the Lean verification pilot (Phase 0); no code change. Merged on 2026-12-14 into [[046-json-reconstruction/spec|spec]].

## MODIFIED
- Ids FR-001..FR-009 are renumbered FR-046-001..FR-046-009 (map in the spec).
- FR-046-004 becomes formal (algorithm, L0) and names `apply_patch`/`json_tree::set` (was: the nonexistent `set_at_path`).
- FR-046-005 names `apply_patch`/`resolve_mut` (was: the nonexistent `append_at_path`).
- Plan 046 diagram and contracts use the same names.
