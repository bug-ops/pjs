---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[065-http-prometheus-metrics/spec|spec]]"
  - "[[059-crate-api-errors-features/spec|059]]"
---

# Delta: upkeep-thread-install-retry

Issues #784 and #806 (removes `once_cell_try`), with `metrics` 0.25 (#810) and `metrics-exporter-prometheus` 0.19 without default features (#805). Merged into [[065-http-prometheus-metrics/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-003 Recorder lifecycle: `install_global_recorder()` uses a `RECORDER.get()` fast path and a `static INSTALL: Mutex<()>` slow path (re-check, install, `set`). It is idempotent, the cell stays empty on failure so the next call retries, and nothing is cached on error. The feature no longer needs `#![feature(once_cell_try)]`.
- FR-007 Upkeep: a named `std` thread (`spawn_upkeep_thread(handle, interval, runs: &'static AtomicU64)`) shall run the recorder upkeep every 5 seconds, independent of any Tokio runtime. It is spawned exactly once per process, right after the first successful install. Each pass runs `run_upkeep()`, then increments `UPKEEP_RUNS` (a static beside `RECORDER`, read through the test-only `pub(crate) fn upkeep_runs() -> u64`), then sleeps, so the first pass does not wait a full interval. A spawn failure is logged once and scraping still drains; `metrics_handler` still runs the upkeep before rendering. `spawn_upkeep_once` and `SPAWNED` are removed. `install_for_router()` and `request_metrics_middleware` keep their signatures.
- Contracts: a plain `#[test]` with `build_recorder()`'s handle and a 10 ms interval sees at least 2 runs within 1 s without `render()`; a plain `#[test]` with no runtime current reads `upkeep_runs()`, calls `install_for_router()`, and sees the counter grow within 2 s (delta assertion, valid when another test installed the recorder first).

## REMOVED
- The statement that a router built outside a runtime starts upkeep at the latest on the first scrape, and the plan note about `OnceLock::get_or_try_init` (nightly `once_cell_try`).
- The open question that `once_cell_try` makes `metrics` nightly-only.

## Deviations
none.
