---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[077-demo-servers/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #877. Merged on 2026-12-07 into [[077-demo-servers/spec|spec]].

## MODIFIED
- FR-004. Was: `websocket-streaming-server` listens on the fixed `127.0.0.1:3001` and ignores its command line. Now: `--host` and `--port` (default 3001) flags; `--help` prints usage and exits 0.

## Deviations
none.
