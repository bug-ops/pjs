---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #822, #829, #833, #837, #861, #866, #871, #872, #873, #874. Merged on 2026-12-07 into [[073-js-client-core/spec|spec]].

## ADDED
- FR-016 Packaging: `VERSION` equals the `package.json` version (injected at build); the published package holds the bundles and one declaration tree for `src`; the UMD bundle is self-contained (own typed event emitter, no `events` dependency) and defines `PJS`.

## MODIFIED
- FR-001. Removed options `priorityStrategy`, `bufferSize` and `maxConcurrentStreams`.
- FR-003. `disconnect()` on HTTP/SSE also calls `POST /pjs/sessions/{sid}/close`.
- FR-004. HTTP/SSE `stream()` resolves only after a server Complete frame and `expectedFrames` frames; a short or unparsable stream rejects. An aborted or failed created stream calls `.../cancel` (best effort). `quickStart` and its `@example` pass `data`.
- FR-006. Statistics of finished streams are kept FIFO, at most 100.
- FR-011. Was: the client synthesizes Skeleton and Complete (`FrameLedger`); SSE uses `EventSource`, headers apply to REST calls only, a data-less connection error can complete the stream. Now: all frames come from the server; SSE is read with `fetch` (`Accept: text/event-stream`) and a bounded line parser, with headers and `AbortSignal` on every request and no polyfill. WebSocket honors `priorityThreshold` by dropping lower-priority frames.
- FR-014. SSE bytes are bounded by the line parser; the server Skeleton adds about one document size to the `maxStreamBytes` budget.

## REMOVED
- Frame synthesis and the `EventSource` heuristics of FR-011.

## Deviations
SSE budget counts response body bytes; the frame GET uses `cache: no-store`; `disconnect()` bounds the close call to 5 s.
