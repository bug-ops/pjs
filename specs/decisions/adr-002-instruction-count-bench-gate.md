---
aliases:
  - ADR-002
  - Instruction-count bench gate
tags:
  - sdd
  - adr
  - decision
  - benchmarks
  - ci
  - pjs
created: 2026-11-18
status: accepted
issue: "#695"
code:
  - crates/pjs-bench/benches/
  - .github/workflows/ci.yml
related:
  - "[[075-bench-suite/spec|075 Bench suite]]"
  - "[[testing-strategy]]"
  - "[[decisions/adr-001-allocator-decision|ADR-001 allocator]]"
  - "[[MOC-specs]]"
---

# ADR-002: Deterministic instruction-count regression gate for benchmarks

## Status

Accepted; gating since #777 with a final limit of +5% instructions (user decision). #695 was the written evaluation. #736 added the `gungraun` dev-dependency (Linux only), the `gungraun_parser` bench and a report-only CI job.

What the hosted report-only runs showed:

- The base counts were identical from run to run, so the measurement noise is far below the limit.
- The head comparisons of those runs are void: base and head shared one Cargo target directory, and Cargo often reused the base artifacts for the head, so base was compared with itself. The job now builds them apart and checks that the head was built and compared.

## Context

The project rule is that a benchmark regression above 10% is a P1. Nothing enforces it: CI does not run `pjs-bench` (it only checks that `client_apply_patches` compiles under `--cfg pjs_bench`), and every bench is a Criterion wall-clock bench. Wall-clock numbers depend on the machine and its load, so spec 075 relies on `noise_threshold(0.15)` for the e2e group and on the quiet-machine A/B procedure from #619. Hosted runners are too noisy to gate a 10% threshold on wall-clock time.

## Decision

1. Use **gungraun 0.20.0** (formerly `iai-callgrind`; current crates.io release verified 2026-11-18) as the deterministic harness. It runs benches under Valgrind Callgrind and reports instruction counts (Ir) with per-benchmark regression limits. It is self-contained: no hosted service.
2. Rejected: `codspeed-criterion-compat`. It would keep the Criterion API but measures through a hosted external service, adding a third-party service dependency and an account/token to the CI trust boundary.
3. Linux only: Valgrind does not run on the macOS development machines, so the gate is a single CI job on `ubuntu-latest`.
4. Job shape: path-filtered to `crates/pjs-core/**` and `crates/pjs-bench/**`; third-party actions pinned to full commit SHAs; the baseline is produced from the base branch and compared against the PR head.
5. Candidate subset (stable, CPU-bound benches only): the parser group, the planner, frame serialization and `client_apply_patches`. I/O-bound and scheduling-sensitive benches (lifecycle, WebSocket controller concurrency) stay Criterion-only.
6. Limit: **+5% Ir**, for every benchmark of the subset. A PR that intends a larger increase changes the limit in the same PR.
7. Supply chain: run `cargo deny check` over gungraun and its dependency tree before adding it (`deny.toml` licenses and advisories), and pin `gungraun-runner` to exactly the same version as the `gungraun` crate, since a mismatch is rejected at runtime.
8. Criterion stays for local wall-clock work. The quiet-machine A/B procedure (#619) remains the only basis for throughput claims; instruction counts do not capture cache, memory-bandwidth or contention effects and do not replace it.

## Consequences

- The 10% rule gets an automated, low-noise gate for the CPU-bound hot paths, at the cost of maintaining a second bench harness and a Valgrind CI job.
- Ir does not reflect SIMD width or memory behaviour one-to-one, so a wall-clock regression can pass the gate and an Ir increase can be harmless; the gate is a tripwire, not a throughput measurement.
- Benches in the subset need gungraun ports (setup excluded from measurement); this duplicates a small amount of bench code unless shared setup is extracted.

## Open follow-ups

- Item 5 is ported (#981): `gungraun_pjs` (priority analysis, patch planning, frame serialization) and `gungraun_client` (patch application), next to `gungraun_parser`. Every benchmark of the base must be compared.
- Callgrind function toggling is unreliable on aarch64: a local run there counts only a fraction of a benchmark. Reproduce the gate on x86_64.

## See also

- [[075-bench-suite/spec|075 Bench suite]]
- [[testing-strategy]]
