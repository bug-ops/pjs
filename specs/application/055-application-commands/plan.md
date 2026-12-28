---
aliases:
  - Application Commands Plan
tags:
  - sdd
  - plan
  - application
  - cqrs
created: 2026-11-15
status: implemented
related:
  - "[[055-application-commands/spec|spec]]"
code:
  - crates/pjs-core/src/application/handlers/command_handlers.rs
verified: 2026-11-15
---

# Plan 055: Application Commands (as built)

## Architecture

```mermaid
sequenceDiagram
  participant H as HTTP handler
  participant C as SessionCommandHandler
  participant R as StreamRepositoryGat
  participant P as EventPublisherGat
  participant D as DictionaryStore
  participant F as FrameStoreGat
  H->>C: GenerateFramesCommand
  C->>C: CommandValidator
  C->>R: begin_stream_delivery_atomic
  R-->>C: StreamDelivery
  C->>F: append_frames
  C->>R: complete_stream_delivery_atomic
  R-->>C: frames, drained events
  C->>P: publish_batch(events)
  C-->>H: frames
  C-)D: train_if_ready(payload) per frame, in a detached task
```

## Design decisions
- Atomic repository calls replaced find-mutate-save to remove lost updates (#457, PR #472, #499).
- Frames are stored before the delivery is committed, so a failed store is retryable; events are published after the commit (#889).
- The dictionary store is a `dyn DictionaryStore` (boxed futures); the frame store is a generic type parameter with `InMemoryFrameStore` default.
- Validation returns `Vec<String>` and is joined once into `ApplicationError::Validation`.

## Public API surface
`pjson_rs::commands` (module), `pjson_rs::application::{commands::*, ApplicationError, ApplicationResult, AdjustmentUrgency}`, `application::handlers::{CommandHandlerGat, QueryHandlerGat, command_handlers::{SessionCommandHandler, CommandValidator}}`.

## Contracts

| Function | Preconditions | Postconditions | Undefined or caller-risk |
|---|---|---|---|
| `handle(CreateSessionCommand)` | limits valid | active session saved, events published once | save OK but publish error leaves the session stored |
| `handle(CreateStreamCommand)` | non-null data, active session below limit | `StreamId`, events published; `SourceDocument` built outside repository locks | errors from domain pass through as `Domain`; byte limits per [[055-application-commands/spec\|spec]] |
| `evict_ended_sessions(grace)` | none | ended sessions removed, their frames and dictionary state purged; finishes even if the caller drops the future | returns the number evicted |
| `handle(GenerateFramesCommand)` | `1..=1000` frames, stream `Streaming`, no unexpired claim | frames stored, delivery committed, stream completed | see [[055-application-commands/spec\|spec]] for claim and rejection cases |
| `handle(CloseSessionCommand)` | session `Active` | session `Completed`, streams cancelled | `Domain(InvalidStateTransition)` otherwise |
| `CommandValidator::validate_*` | none | `Ok` or all violations | pure |

## Testing strategy
- 32 async unit tests in `command_handlers.rs` with `MockRepository` from `crate::test_support` and `RecordingEventPublisher`.
- Concurrency regression tests for lost updates and event leakage.
- HTTP-level coverage in `tests/http_axum_endpoints.rs`.
- No fuzz target; no benchmark for handlers (`gat_query_benchmarks` covers the query side).

## Security notes
Input caps (FR-009), bounded frame batch (`MAX_FRAMES_PER_REQUEST`), timeouts bounded to avoid timestamp overflow, dictionary training skips errors rather than failing the request.
