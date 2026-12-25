---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
related:
  - "[[044-domain-entities-events-priority-heuristic/spec|spec]]"
---

# Delta: shared-leaf-rule-and-two-stage-sort

Issues #924 and #930. Merged on 2026-12-25 into [[044-domain-entities-events-priority-heuristic/spec|spec]].

## MODIFIED
- FR-044-005 skeleton. The leaf placeholders are `services::LeafKind::placeholder`, also used by `PriorityStreamer`. Output is unchanged.
- FR-044-027 status. Was: keys sharing more than 16 bytes are slower to extract. Now: each run of keys tied on the first 16 bytes is prefixed again after the bytes the whole run shares; a single key that diverges soon after byte 16 removes the gain for its run. Patch order is unchanged.

## Deviations
None. 10000 keys, minimum of 2100 calls: a shared 22-byte prefix -35%, 37 bytes -39%, 52 bytes -41%, 100 bytes -49%, `field_N` -1%.
