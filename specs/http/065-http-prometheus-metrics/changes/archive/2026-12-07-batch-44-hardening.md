---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[065-http-prometheus-metrics/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #856. Merged on 2026-12-07 into [[065-http-prometheus-metrics/spec|spec]].

## MODIFIED
- FR-005. `pjs_frames_total` counts the Skeleton and Complete frames of `generate-frames`.
- FR-006/FR-009. No series changes: cached and uncached paths build labels through shared constructors and render identical label sets; `format` values come from one `as_str()`.

## Deviations
none.
