---
aliases:
  - Prometheus metrics endpoint
tags:
  - sdd
  - spec
  - http
  - metrics
  - observability
created: 2026-11-15
status: partial
priority: P3
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[009-realtime-metrics-observability/spec|Real-time metrics and observability]]"
  - "[[060-http-rest-api/spec|HTTP REST API]]"
code:
  - crates/pjs-core/src/infrastructure/http/metrics.rs
  - crates/pjs-core/src/infrastructure/http/axum_adapter.rs
  - crates/pjs-core/src/application/handlers/command_handlers.rs
  - crates/pjs-core/src/infrastructure/http/streaming.rs
  - crates/pjs-core/tests/http_metrics_install_failure_acceptance.rs
verified: 2026-12-07
---

# Prometheus `/metrics` endpoint

> [!info] Status
> `partial`: the scrape endpoint, eager recorder install, HTTP request series, state gauges, WebSocket gauge and rate-limit/bytes counters are implemented; `pjs_frames_total` is the only domain metric. Broader observability goals live in [[009-realtime-metrics-observability/spec|009]].

## Overview

**Problem.** Operators need a standard scrape target.

**Goal.** With feature `metrics`, `GET /metrics` renders the process-global Prometheus recorder.

**Out of scope.** Authentication of `/metrics`, `pjs_frames_total` for WebSocket frames.

Feature gate: `metrics` = `http-server` + `metrics` + `metrics-exporter-prometheus`. It needs no nightly feature gate (#806).

## User Stories

- As an operator I scrape `/metrics` with Prometheus.
- As an embedder I can call `install_global_recorder()` early to share the recorder.

## Functional Requirements

### FR-001 Route

When `metrics` is enabled, `public_routes` shall register `GET /metrics` -> `metrics_handler::<R, P, F>` (generic over `PjsAppState`); it is unauthenticated and (when rate limiting is configured) still subject to the common stack.

### FR-002 Rendering

Every router builder that mounts `/metrics` shall call `install_global_recorder()` while being built (eager install; a failure is logged once and building continues). `metrics_handler` shall still install the recorder if that failed (idempotent retry), run the recorder upkeep, and return `200` with `Content-Type: text/plain; version=0.0.4; charset=utf-8` and `PrometheusHandle::render()` as the body.

### FR-003 Recorder lifecycle

`install_global_recorder()` shall store the first successful `PrometheusHandle` in a `OnceLock` and return clones thereafter (a `RECORDER.get()` fast path, then a `static INSTALL: Mutex` slow path that re-checks, installs and sets); on failure nothing is cached and the next call retries; the raw error is logged once per process and the caller receives `PjsError::HttpError("failed to install metrics recorder")`.

### FR-006 Request series

A metrics middleware, applied as the last (outermost) layer of every router builder, shall record for each request `http_requests_total{method,route,status}` (counter) and `http_request_duration_seconds{method,route}` (histogram with explicit buckets, no `status` label). The duration covers the time to the response head only, so SSE/NDJSON streaming responses record near-zero latency there; the lifetime of a streamed body is recorded by FR-009 (#783). Once the recorder is installed, handles are cached per route template, method and status (`RouteCache`, DashMap keyed by the `MatchedPath` template, which the middleware clones by `Arc`), so the steady path allocates nothing in pjs code; the exporter's histogram storage still allocates a block every few samples (#788). Residuals: the first request of each series allocates; when an embedder owns the global recorder the cache is bypassed and every request resolves its handles again; cached handles assume the exporter has no idle timeout (none is configured) and bind to a local recorder (`metrics::with_local_recorder`) if the first record is made inside one (pjs never installs local recorders). `route` is the `MatchedPath` template or `unmatched`, never the raw URI. `method` is one of `GET|HEAD|POST|PUT|PATCH|DELETE|OPTIONS|other`. Routes an embedder adds after the builder returns are not measured.

### FR-007 Upkeep

A named std thread (`pjs-metrics-upkeep`, independent of any Tokio runtime) shall run the recorder upkeep every 5 seconds. It is spawned exactly once per process, right after the first successful install, so a router built outside a runtime still drains samples (#784). Each pass runs the upkeep, then increments a static run counter (`UPKEEP_RUNS`, beside `RECORDER`), then sleeps, so the first pass does not wait a full interval. A spawn failure is logged once and scraping still drains; `metrics_handler` also runs the upkeep before rendering. Tests: a plain `#[test]` with no runtime current calls `install_for_router()` and sees the counter grow, and one with a 10 ms interval sees at least 2 runs within 1 s without `render()`.

### FR-008 State, WebSocket and transport series

With `metrics`, the following are emitted:

| Series | Type | Source |
|---|---|---|
| `pjs_active_sessions`, `pjs_active_streams` | gauge | set at scrape time from the system stats query over all owners (`StatsScope::All`), refreshed at most once per second per `PjsAppState` (clones share the throttle; a failed refresh releases the slot so the next scrape retries) |
| `pjs_websocket_connections` | gauge | `websocket-server` only; drop guard around each connection loop |
| `pjs_rate_limited_total{transport}` | counter | HTTP `429` from the rate-limit middleware (`http`); inbound WebSocket frame rejected by the message budget (`websocket`) |
| `pjs_bytes_sent_total{transport}` | counter | bytes of each body chunk of `frames/stream` and of each `BatchFrameStream` batch (`http`, not the JSON frame endpoints); bytes of each WebSocket text message written (`websocket`) |

`transport` is `http` or `websocket`. The four transport counters are cached `CachedCounter` handles, resolved only after the recorder is installed (#788). WebSocket frame production still does not increment `pjs_frames_total`.

### FR-009 Stream duration

The `frames/stream` response and `BatchFrameStream::into_stream` shall create a `StreamDurationTimer` drop guard that records `http_stream_duration_seconds{format}` once when the response body is dropped: at the natural end, on client disconnect mid-body, and when the body is never polled. The clock starts at the first body poll (`begin()`, first call wins), so the value is the body lifetime from first poll to end or drop; a body dropped before any poll records a zero sample (one sample per request). No other response is instrumented. `format` is the closed set `ndjson` (`Json` and `NdJson`), `sse` or `binary`. The histogram uses explicit buckets 0.005, 0.01, 0.05, 0.1, 0.5, 1, 5, 10, 30, 60, 300 seconds, registered in the recorder install closure (`http_request_duration_seconds` keeps its own 0.001..10 s buckets). Without the `metrics` feature the guard is a no-op stand-in (#783).

### FR-004 Error exposure

On install failure the handler shall respond `500` with the fixed body `metrics recorder unavailable`; the underlying error text never reaches the client (issue #323).

### FR-005 Emitted metrics

`SessionCommandHandler` shall increment counter `pjs_frames_total` by the number of frames after publishing events, in the `GenerateFramesCommand` handler (`command_handlers.rs`, under `#[cfg(feature = "metrics")]`). The count includes the Skeleton and Complete frames of `generate-frames`. WebSocket frame production does not increment it ("HTTP throughput only", issue #239). Cached and uncached metric paths build labels through shared constructors (#856).

## Non-Functional Requirements

- NFR-SEC-001: unauthenticated; deploy behind a network boundary or scrape-only listener [NEEDS CLARIFICATION: no guidance in code on isolating `/metrics`].
- NFR-TEST-001: unit test `install_is_idempotent` in `metrics.rs`; `install_once` seam tests (a failed install leaves the cell empty and retries; 8 concurrent first calls run the closure once); `try_acquire_at(elapsed_ms)` throttle seam tests at INTERVAL-1, INTERVAL and under 8 threads; `tests/http_metrics_install_failure_acceptance.rs` (a foreign recorder owns the global slot: two scrapes return 500 with the generic body and `install_global_recorder()` is `Err`); route-presence tests in `axum_adapter.rs` (`test_metrics_router_has_metrics_route`).

## Data Model

`RECORDER: OnceLock<PrometheusHandle>` (process global); no custom types.

## Edge Cases and Errors

| Case | Behaviour |
|---|---|
| Another recorder already installed globally | install fails, 500 `metrics recorder unavailable`, retried on next call |
| Feature off | route absent (404) |
| Concurrent first calls | one performs the install |

## Success Criteria

- After a generate-frames request, `/metrics` contains `pjs_frames_total`.

## Agent Boundaries

- Always: keep error text server-side only.
- Ask first: adding labels (cardinality) or metrics on request paths.
- Always: every label value comes from a closed or route-table-bounded set.
- Never: add session or client identifiers as metric labels.

## Open Questions

- `GET /pjs/stats` (`SystemStatsResponse`) is the other observability surface and is not Prometheus-backed.
- `http_stream_duration_seconds` has no `route` label (one streaming route); revisit if more streaming routes appear.
- Building a router claims the process-global recorder: an embedder that installs its own recorder must do so before building the router.

## See Also

- [[009-realtime-metrics-observability/spec|009]], [[060-http-rest-api/spec|060]]
