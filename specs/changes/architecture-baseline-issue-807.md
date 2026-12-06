---
tags:
  - sdd
  - delta
created: 2026-12-06
status: open
related:
  - "[[architecture-baseline]]"
  - "[[052-domain-gat-ports/spec|052]]"
  - "[[constitution]]"
---

# Delta: architecture-baseline for the #807 batch

`architecture-baseline.md` is a registry, not a capability spec, so its delta lives here. Applied to the baseline at S-end, after the code lands; then this file moves to `specs/changes/archive/`.

## MODIFIED
- Section 4 "GAT-based async ports": the pattern is stable return-position `impl Trait` in traits (#806); no `#![feature(impl_trait_in_assoc_type)]`. `gat_port!` expands to `fn m(..) -> impl Future<Output = DomainResult<T>> + Send;` and no longer uses `pastey`. Four ports remain in `domain/ports/gat.rs`: `StreamRepositoryGat`, `StreamStoreGat`, `FrameStoreGat`, `EventPublisherGat` (#807). `CommandHandlerGat`, `QueryHandlerGat` and `pjs-domain` `EventSubscriber` use the same shape. The "1.82x claim" paragraph stays.
- Section 2.4 (domain events): `DomainEvent` has 10 variants and a `DomainEventKind` discriminant; `StreamCancelled` is emitted on session close (spec 044).
- Section 2.5 (ports): drop the `EventStoreGat` row and renumber the table to the four remaining ports.
- Section 4 rule: "hot-path port uses `gat_port!` (RPITIT); cold-path port may box, with the choice documented" is unchanged in substance.
- Section 2.6 (domain services): only `ValidationService` remains; `GatStreamingOrchestrator`, `GatOrchestratorFactory`, `OrchestratorConfig`, `HealthStatus` are removed.
- Section on layering: the `use tokio::` test-module list drops `services/gat_orchestrator.rs`.
- Section on adapters: `InMemoryMetricsCollector` is removed; `InMemoryEventPublisher` keys events by `DomainEventKind`.
- Section on `unsafe`: `pjson-rs` has a crate-level `#![deny(unsafe_code)]`; `parser::buffer_pool` is the opt-in module (`#[expect(unsafe_code, reason)]`); `AlignedBuffer` is a `Vec<u8, SimdAligned>` newtype (spec 040).
- Section on feature `metrics`: no nightly feature gate; recorder install is idempotent and retried on failure, upkeep runs on a named std thread (spec 065).

## REMOVED
- Drift registry: D19 (`EventStoreGat` has no production implementation) is resolved by removal; D20 (`unsafe` without adjacent SAFETY comment in `AlignedAllocator`) is resolved by deleting `parser/aligned_alloc.rs`, subject to the `undocumented_unsafe_blocks` lint of P4.

## Deviations
none yet.
