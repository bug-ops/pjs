---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[065-http-prometheus-metrics/spec|spec]]"
---

# Delta: stream-duration-and-handle-cache

Issues #783, #788, #786, #818. Merged into [[065-http-prometheus-metrics/spec|spec]] on 2026-12-06.

## ADDED
- FR-009: `http_stream_duration_seconds{format}` histogram (`ndjson|sse|binary`, buckets 0.005..300 s) recorded by a drop guard on the `frames/stream` route only; the clock starts at the first body poll and an unpolled body records 0.
- NFR-TEST-001: `install_once` retry and once-only tests, throttle boundary tests, install-failure acceptance binary.

## MODIFIED
- FR-006: `http_request_duration_seconds` is documented as time to response head; handle caches per route, method and status; residuals (first request allocates, embedder-owned recorder uncached, local-recorder binding, no exporter idle timeout).
- FR-008: transport counters are cached handles.

## Deviations
none.
