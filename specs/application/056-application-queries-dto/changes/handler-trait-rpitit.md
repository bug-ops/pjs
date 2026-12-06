---
tags:
  - sdd
  - delta
created: 2026-12-06
status: open
related:
  - "[[056-application-queries-dto/spec|spec]]"
  - "[[052-domain-gat-ports/spec|052]]"
---

# Delta: handler-trait-rpitit

Issue #806. Open until the batch PR merges.

## MODIFIED
- FR-002: `QueryHandlerGat<TQuery>` mirrors `CommandHandlerGat`: `type Response` and `fn handle(&self, query: TQuery) -> impl Future<Output = ApplicationResult<Self::Response>> + Send;`, with no `HandleFuture` associated type. `SessionQueryHandler`, `StreamQueryHandler` and `SystemQueryHandler` implement it with `async fn handle`.

## Deviations
none yet.
