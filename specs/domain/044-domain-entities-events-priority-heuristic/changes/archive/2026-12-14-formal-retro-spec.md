---
tags:
  - sdd
  - delta
created: 2026-12-14
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
  - "[[082-protocol-core-formal-model/spec]]"
---

# Delta: formal-retro-spec

Retro-specification for the Lean verification pilot (Phase 0); no code change. Merged on 2026-12-14 into [[044-domain-entities-events-priority-heuristic/spec|spec]].

## ADDED
- FR-044-026 plan coverage and withholding (formal, target L1).
- FR-044-027 deterministic patch order and frame chunking (formal, target L1).

## MODIFIED
- FR-044-025 points to FR-044-026 and FR-044-027.
- Edge cases: a key such as `"a.b"` is patched (was: "its subtree is not patched", stale); `max_depth = 0` with a withheld object root yields a `null` skeleton.
- Spec status `implemented` to `partial`.

## REMOVED
- NFR-DET-044-001 (tie order follows `HashMap` iteration) and its open question; replaced by FR-044-027.

## Deviations
The order clause of FR-044-027 describes behaviour the code does not have yet; it is delivered by a separate prerequisite fix.
