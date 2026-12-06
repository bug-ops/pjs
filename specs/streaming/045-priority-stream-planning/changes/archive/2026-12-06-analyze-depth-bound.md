---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[045-priority-stream-planning/spec|spec]]"
  - "[[067-websocket-wire-protocol/spec|067]]"
---

# Delta: analyze-depth-bound

Issue #782. `PriorityStreamer::analyze` recursed without a bound over untrusted documents. Merged into [[045-priority-stream-planning/spec|spec]] on 2026-12-06.

## ADDED
- FR-011 Depth bound: `analyze` shall begin with an iterative depth probe (no recursion). When the container nesting depth D (the root container is depth 1) exceeds `MAX_PATCH_PATH_DEPTH` (128), it shall return `Err(PlanRejected(PlanError::PathTooDeep { depth: D, max: MAX_PATCH_PATH_DEPTH }))` without entering the recursive walk. A document of depth 128 or less is never rejected for depth, and anything `serde_json::from_str` accepts by default (recursion limit 128) passes.
- `PlanError::PathTooDeep` has two meanings:
  - in the WebSocket planner it is the patch path length, capped at `MAX_PATCH_PATH_DEPTH`;
  - in `analyze` it is the container nesting depth, which rejects conservatively: an empty container at depth 129 is refused although its path length is 128, which a client would accept.
  - The variant and field docs in `error.rs` say so.
- Contracts: precondition none (any `JsonData`); postcondition on `Ok` is the plan of FR-001; on depth above 128 the error above and no allocation of frames. No new error variant; the match in `infrastructure/websocket/protocol.rs` is unchanged.
- Tests: depth 128 accepted, 129 rejected; property for default `serde_json` parity; the `priority_streamer` bench stays within 5 percent.

## MODIFIED
- Edge case row "`analyze` error": `analyze` returns `Err` for a document nested deeper than 128 containers (`PathTooDeep`).

## Deviations
none.
