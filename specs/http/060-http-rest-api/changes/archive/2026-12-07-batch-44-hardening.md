---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #861, #863, #864, #867, #868, #870. Merged on 2026-12-07 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-009 `POST /pjs/sessions/{session_id}/streams/{stream_id}/cancel`: 204 for an active stream (expired session allowed); 409 if finished; 404 if unknown.
- FR-010 `POST /pjs/sessions/{session_id}/close`: 204 for a stored-`Active` session (expired allowed); active streams are cancelled and the dictionary evicted; repeat 409; unknown 404.

## MODIFIED
- FR-001. The route table gains the two routes above (protected).
- FR-002. Was: auth constructors take `ApiKeyAuthLayer`. Now: any `Layer<Route>` ([[007-http-auth-middleware/spec|007]] FR-011).
- FR-003. Was: allowed headers `Content-Type`, `Authorization`. Now: also `x-pjs-api-key`; exposed headers `retry-after`, `x-ratelimit-limit`, `x-ratelimit-remaining`, `x-ratelimit-reset`, `x-total-count`.
- FR-004. The `User-Agent` is stored even without `client_info`, truncated to 256 bytes.
- FR-005. Was: `generate-frames` returns patch frames and leaves the stream `Streaming`. Now: it returns `[Skeleton, Patch x k, Complete]` (`max_frames` bounds `k`, so up to 1002 frames) and completes the stream, also when `priority_threshold` filtered leaves; a repeat is 409. `POST .../streams` is 409 when active streams equal the limit. Beyond 100 finished streams per session the oldest are evicted with their frames and answer 404. Create, start and generate need an unexpired session (409); cancel and close do not.
- FR-006. `state` also accepts `Expired`.
- FR-007. `Application(Domain)` status follows [[017-axum-error-http-status-mapping/spec|017]] FR-006 instead of a flat 500.

## Deviations
Withheld values are absent from the Skeleton; finished streams return `"source_data": null`.
