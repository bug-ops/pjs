---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[054-domain-services/spec|spec]]"
  - "[[052-domain-gat-ports/spec|052]]"
---

# Delta: remove-gat-orchestrator

Issue #807. `GatStreamingOrchestrator` had no caller and simulated processing. Merged into [[054-domain-services/spec|spec]] on 2026-12-06.

## MODIFIED
- Overview Goal: document `domain::services::ValidationService` only. Frontmatter aliases and `code` drop `gat_orchestrator.rs`.
- Status stays `partial`: `ValidationService` still has no production caller.

## REMOVED
- FR-008 Orchestrated priority streaming, FR-009 Concurrent orchestration, FR-010 Orchestrator health, FR-011 Construction: `GatStreamingOrchestrator`, `GatOrchestratorFactory`, `OrchestratorConfig`, `HealthStatus`, `StreamingStats`. `domain/services/gat_orchestrator.rs` is deleted, with its re-exports in `services/mod.rs`, `domain/mod.rs` and `lib.rs`.
- Edge case rows for the orchestrator (unknown session, over-cap inputs).
- Open Questions: the orchestrator caller, `health_check` event pollution, `HealthStatus.status` as a string, dead `cache_*` fields, silent truncation, and the "wire to a real sink or remove" marker (resolved by removal).
- Agent boundary "wiring the orchestrator into HTTP/WebSocket".

## Deviations
none.
