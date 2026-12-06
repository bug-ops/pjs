---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[055-application-commands/spec|spec]]"
  - "[[052-domain-gat-ports/spec|052]]"
---

# Delta: handler-trait-rpitit

Issue #806. Merged into [[055-application-commands/spec|spec]] on 2026-12-06.

## MODIFIED
- `CommandHandlerGat<TCommand>` shall declare `type Response` and `fn handle(&self, command: TCommand) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;`. The `HandleFuture<'a>` associated type is removed. `SessionCommandHandler<R, P, F = InMemoryFrameStore>` implements it with `async fn handle` for all seven commands; bounds are unchanged (`R: StreamRepositoryGat`, `P: EventPublisherGat`, `F: FrameStoreGat`).
- The future is `Send` and statically dispatched; test mocks implement the trait with `async fn`.

## Deviations
none.
