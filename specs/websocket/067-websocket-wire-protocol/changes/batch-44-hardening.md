---
tags:
  - sdd
  - delta
created: 2026-12-06
status: draft
related:
  - "[[067-websocket-wire-protocol/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #875. Open delta against [[067-websocket-wire-protocol/spec|spec]].

## MODIFIED
- FR-005 (and FR-002 `priority_mapping`). Was: priority is `priority_mapping[top-level key]`, else `Priority::HIGH`. Now: the mapping overrides the shared default heuristic ([[066-websocket-server-transport/spec|066]] FR-011). Message shapes are unchanged.

## Deviations
none yet.
