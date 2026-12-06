---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[066-websocket-server-transport/spec|spec]]"
---

# Delta: close-linger

Issues #815, #786, #816. Merged into [[066-websocket-server-transport/spec|spec]] on 2026-12-06.

## ADDED
- FR-012: close linger after 1008 (in-loop and pre-loop) and 1001; 1 s, 256 frames and 64 KiB cumulative payload (byte cap checked after each frame, overshoot at most one frame); runs only when the Close frame was written; per-IP and semaphore bounds; shutdown adds up to 1 s per unresponsive connection.

## MODIFIED
- FR-004, FR-005 and the Edge Cases table reference the linger after 1008 and 1001.

## Deviations
none.
