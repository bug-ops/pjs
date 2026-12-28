---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[065-http-prometheus-metrics/spec|spec]]"
---

# Delta: response-memory-limits

Merged on 2026-12-28 into [[065-http-prometheus-metrics/spec|spec]].

## MODIFIED
- The bytes counter and the stream duration of `frames/stream` are recorded by its own response body, per chunk of at most 64 KiB; `BatchFrameStream::into_stream` still records its own.
