---
tags:
  - sdd
  - delta
created: 2026-12-06
status: open
related:
  - "[[052-domain-gat-ports/spec|spec]]"
  - "[[054-domain-services/spec|054]]"
  - "[[057-in-memory-repositories/spec|057]]"
  - "[[058-event-metrics-dictionary-adapters/spec|058]]"
---

# Delta: rpitit-ports-dead-port-removal

Issues #806 (stable return-position `impl Trait` in traits, MSRV 1.100) and #807 (dead ports removed). Open until the batch PR merges; then applied to [[052-domain-gat-ports/spec|spec]] and moved to `changes/archive/`.

## MODIFIED
- FR-001: `gat_port!` shall emit `pub trait X: Send + Sync` with, per `async fn m(..) -> T;`, the method `fn m(..) -> impl ::core::future::Future<Output = DomainResult<T>> + ::core::marker::Send;` (RPITIT, stable). There are no associated `MFuture` types, no `#![feature(impl_trait_in_assoc_type)]` and no `pastey` re-export (`pjson_rs::__pastey` is removed). Implementors may write `async fn m(..)`. The `&self` and `&mut self` receivers stay supported; every method still returns `DomainResult<T>`.
  - Old: `type MFuture<'a>: Future<Output = DomainResult<T>> + Send + 'a where Self: 'a` plus `fn m(..) -> Self::MFuture<'_>`.
- FR-004: `update_stream_status(stream_id, StreamTransition)`; `find_streams_by_session(StreamFilter)` filters by `StreamState` (see the 057 delta). `StreamStatus` is removed.
- FR-009: only `SessionPagination = Pagination<SessionSortField>` remains; `FramePagination` and `FrameSortField` are removed.
- FR-010: `StreamFilterBuilder::build` rejects an empty `statuses` list (`NonEmptyStatuses`), now a non-empty set of `StreamState`.
- NFR-PERF-001: ports on the request path (FR-003..FR-006) are statically dispatched `impl Future` returns; evidence unchanged (`gat_query_benchmarks`; a regression above 10 percent is a defect).
- Section 5 Data Model: drop `FrameQueryResult`, `StreamMetadata`, `CacheStatistics`; replace `StreamStatus` with the domain `StreamState` and add `StreamTransition { Start, Complete, Fail { reason: String }, Cancel }`.

## ADDED
- FR-015 Handler and subscriber traits share the port shape: `CommandHandlerGat<C>` and `QueryHandlerGat<Q>` (`application/handlers`) declare `fn handle(&self, c: T) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;` (see the 055 and 056 deltas), and `pjson_rs_domain::events::EventSubscriber` declares `fn handle(&self, event: &DomainEvent) -> impl Future<Output = DomainResult<()>> + Send;` (RPITIT is inside the 1.89 MSRV of `pjs-domain`).
- Contracts:
  - Every `gat_port!` and handler-trait future is `Send` and statically dispatched.
  - `update_stream_status(id, t)`: a missing stream returns `StreamNotFound`; `Start` needs `Preparing`, `Complete` needs `Streaming`, `Fail` and `Cancel` need an active stream, otherwise `InvalidStateTransition`; `Fail` stores its reason verbatim.

## REMOVED
- FR-002: `FrameSourceGat`, `FrameSinkGat`, `FrameSinkGatExt`.
- FR-007: `MetricsCollectorGat`, `SessionMetricsGat`.
- FR-008: `FrameRepositoryGat`, `EventStoreGat`, `CacheGat` (with `CacheExtensions`), `SessionTransactionGat`, `FrameWriterGat`, `WriterFactoryGat`, `ConnectionMonitorGat`. In total 11 port traits and `FrameSinkGatExt` go (#807); four ports remain: `StreamRepositoryGat`, `StreamStoreGat`, `FrameStoreGat`, `EventPublisherGat`.
- FR-011: `domain/ports/writer.rs` (`WriterConfig`, `WriterMetrics`, `BackpressureStrategy`, `ConnectionState`, `ConnectionMetrics`).
- Open Questions: "seven declared ports have no implementation" and "`StreamStatus::Paused` has no `StreamState` counterpart" (both resolved by removal), "`CLAUDE.md` lists five traits" (now four; CLAUDE.md is not a spec file). "`gat_port!` bound is always `Send + Sync`" stays open.
- Frontmatter `code`: `domain/ports/writer.rs`.

## Deviations
none yet.
