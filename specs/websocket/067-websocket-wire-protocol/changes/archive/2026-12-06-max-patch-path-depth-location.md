---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[067-websocket-wire-protocol/spec|spec]]"
  - "[[045-priority-stream-planning/spec|045]]"
  - "[[069-transport-features-and-limits/spec|069]]"
---

# Delta: max-patch-path-depth-location

Issue #782. Merged into [[067-websocket-wire-protocol/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-009 and the Data Model: `MAX_PATCH_PATH_DEPTH` (128) is defined in the ungated `stream::patch` module so `PriorityStreamer::analyze` can use it without the `websocket-*` features. `infrastructure::websocket::protocol` re-exports it (`pub use crate::stream::patch::MAX_PATCH_PATH_DEPTH;`), so the public path `infrastructure::websocket::MAX_PATCH_PATH_DEPTH` is unchanged.
- Edge case row "Path over 128 segments": unchanged (decodes; refused when applied with `PathTooDeep`). Plan 066 and spec 069 limit table (`MAX_PATCH_PATH_DEPTH`, 128 segments) point to the same constant; 069's code column now reads `stream::patch::MAX_PATCH_PATH_DEPTH`.

## Deviations
none.
