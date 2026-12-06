---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[073-js-client-core/spec|spec]]"
  - "[[067-websocket-wire-protocol/spec|067]]"
  - "[[022-ci-js-client-enforcement/spec|022]]"
---

# Delta: transport-limits-experimental

Issues #780 and #793. Merged into [[073-js-client-core/spec|spec]] on 2026-12-06.

## ADDED
- FR-014 Stream byte budget: an internal `StreamByteBudget` (`src/transport/limits.ts`, not exported from `index.ts`) shall be used by `WebSocketTransport`, `HttpTransport` and `SSETransport`. Once the cumulative UTF-8 bytes of a stream exceed `maxStreamBytes`, the stream fails with `ProtocolError` exactly once and the reader or source is closed.
- FR-015 Experimental transports: `HttpTransport`, `SSETransport` and `WebSocketTransport` carry a TSDoc `@experimental` tag.
- Contracts: the NDJSON reader scans from the last offset, and its line buffer is bounded by the budget; a failed budget closes the reader and no further frame is emitted.
- Tests: HTTP and SSE tests mirror the WebSocket cases.

## MODIFIED
- FR-009 `JsonReconstructor`: a path with more than `MAX_PATCH_PATH_DEPTH` (128) segments is skipped (counted in `skippedPatches`) on every transport by the reconstructor itself, not only by the WebSocket transport (documented behaviour change for direct users of `JsonReconstructor`).
- FR-011: the receiver limits of `WebSocketTransport` (128-segment path, `maxStreamBytes`) now also bound the HTTP and SSE transports through `StreamByteBudget`.

## REMOVED
- typedoc: the `docs` script and the `typedoc` dependency are removed from `crates/pjs-js-client` (the GHSA-g3hv entry in its `osv-scanner.toml` goes with them); see the 022 delta.

## Deviations
none.
