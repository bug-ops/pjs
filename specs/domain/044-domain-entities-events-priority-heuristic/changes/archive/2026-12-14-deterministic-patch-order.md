---
tags:
  - sdd
  - delta
created: 2026-12-14
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
  - "[[082-protocol-core-formal-model/tasks]]"
---

# Delta: deterministic-patch-order

Issue #920, task T001 of spec 082. Merged on 2026-12-14 into [[044-domain-entities-events-priority-heuristic/spec|spec]].

## MODIFIED
- FR-044-005 patch order. Old: "extracted patches are sorted by descending priority;" New: "extracted patches are sorted by descending priority, then by path ascending (FR-044-027);"
- FR-044-027 status. Old: "Status: partial. Chunking is done; the order clause is **not satisfied**: ties follow `HashMap` iteration order (`services/patch_plan.rs`, `Walk::visit`). The fix (#920) is a prerequisite PR (task T001 of [[082-protocol-core-formal-model/tasks|082 tasks]])." New: "Status: done (behaviour, #920), formalization pending. `plan_patches` walks object members in key byte order and sorts stably by priority. Known cost: extraction of wide objects whose keys share a prefix longer than 16 bytes is slower (#930)."
- Spec status `partial` to `implemented`.

## Deviations
None. The `pjs-bench` criterion run measured +2.2% / +0.5%, within the 10% limit; the slower long-shared-prefix case is tracked in #930.
