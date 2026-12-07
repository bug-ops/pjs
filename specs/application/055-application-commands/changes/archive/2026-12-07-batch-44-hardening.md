---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[055-application-commands/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #844, #855, #858, #859, #861. Merged on 2026-12-07 into [[055-application-commands/spec|spec]].

## ADDED
- FR-012 `CancelStreamCommand { session_id, stream_id }`: calls `cancel_stream_atomic` and publishes the events.
- FR-013 Eviction cleanup: WHEN a command's events contain `StreamEvicted` THE SYSTEM SHALL call `delete_frames_for_stream` for that stream; a failure is logged with `warn!` and not propagated. WHEN the events of the same atomic call contain `StreamEvicted` for a stream THE SYSTEM SHALL NOT append frames for that stream. After `append_frames` for a stream, the handler shall check that the stream is still in the session and otherwise call `delete_frames_for_stream` (a concurrent command may have evicted it between the atomic commit and the append); a failure of that delete is logged with `warn!` and not propagated.

## MODIFIED
- FR-001. Was: `CreateSessionCommand { config, client_info, user_agent, ip_address }`. Now: `{ config, client: ClientInfo }`. Eight commands.
- FR-002/FR-003. Was: `SessionCommandHandler<R, P, F = InMemoryFrameStore>` with `new(repo, publisher)`, `with_dictionary_store`, `with_stores`. Now: no default type parameter and one constructor `new(repository, event_publisher, dictionary_store, frame_store)`; the application layer does not name infrastructure types.
- FR-004. Was: client info is set only when `client_info` is `Some`. Now: `client` is always forwarded.
- FR-005. `CloseSession` also calls `evict_session` after a successful close (error: `warn!`).
- FR-006. Was: `create_stream_patch_frames_atomic`, patch frames only, every frame serialized for `train_if_ready`, errors ignored. Now: `generate_stream_frames_atomic` returns `[Skeleton, Patch x k, Complete]` and completes the stream (repeat: `InvalidStreamState`); a frame is serialized for training only when `wants_samples` is true; the first `train_if_ready` error of a command is logged once and training stops for that batch (same for FR-007).

## REMOVED
- FR-003 `with_dictionary_store` and `with_stores`.

## Deviations
FR-013: no pre-append skip; the `stream_exists` re-check after `append_frames` covers both the same-call and the concurrent eviction.
