---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
---

# Delta: limits-validation-and-node-floor

Issues #781, #785, #812, #817. Merged into [[073-js-client-core/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-009, FR-011, FR-014: `maxStreamBytes` validated (`ConfigurationError`); WebSocket pre-parse bound; SSE `error` event charged and no longer completes the stream; depth bound is path length plus value depth at most 128 (`exceedsPatchDepth`); a throwing `Complete` listener no longer escapes `onmessage`.
- NFR-ENV-001: `engines.node` `^22.20.0 || >=24.5.0`.

## Deviations
- The protected `sse-error-event` test was relaxed to "no server-error event, only the overflow `ProtocolError`" (the transport emits every non-abort failure as an error event).
