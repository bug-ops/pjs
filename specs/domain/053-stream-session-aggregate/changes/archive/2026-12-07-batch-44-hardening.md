---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #858, #861, #864. Merged on 2026-12-07 into [[053-stream-session-aggregate/spec|spec]].

## ADDED
- FR-011 Finished-stream retention: WHEN a stream finishes (complete, cancel, fail, close, auto-complete) and the session holds more than `MAX_FINISHED_STREAMS_PER_SESSION` (100) finished streams THE SYSTEM SHALL, in the same aggregate call, remove the finished stream with the lowest finish number and queue `StreamEvicted`. The order key is a per-session monotonic finish counter recorded on the stream when it finishes (part of the serialized aggregate), not `completed_at` or the id, so it is deterministic under a fixed clock. Invariant after every operation: finished streams <= 100.
- FR-012 Cancel: `cancel_stream(id)` requires an active (`Preparing`/`Streaming`) stream (else `InvalidStateTransition`, unknown id `StreamNotFound`), decrements `active_streams`, emits `StreamCancelled`. It is allowed on an expired session.
- FR-013 Expiry: `state()` shall return `Expired` when the stored state is `Initializing` or `Active` and `now > expires_at`; `is_active()` is `state() == Active`. Create stream, start stream, generate, batch generate, config update and complete shall fail with `InvalidSessionState` on an expired session; cancel and close are allowed.

## MODIFIED
- FR-002. Was: `force_close_expired()` sets `Failed`. Now: it sets `Expired`, drains all streams and resets `active_streams` to 0. Was: `close()` cancels active streams. Now: it also decrements `active_streams` per cancelled stream; its precondition is stored state `Active` (expired allowed).
- FR-003. Was: reject when `streams.len() >= max_concurrent_streams`; the limit counts all streams in the map. Now: reject when `stats.active_streams >= max_concurrent_streams`; finished streams never count.
- FR-005. Was: `create_stream_patch_frames`, `extract_prioritized_patches_for_stream`, `commit_patch_frames_for_stream`. Now: `plan_stream_frames` (read-only) and `commit_stream_frames`, which produces `[Skeleton, Patch.., Complete]`, counts every frame in the stats, completes the stream with the same bookkeeping as `complete_stream` and emits `FramesBatched`, `StreamCompleted` and any `StreamEvicted`. This happens even when the threshold dropped leaves (their keys stay in the Skeleton as null). The all-streams batch path stays patch-only.
- FR-006. Was: `set_client_info(client_info, user_agent, ip_address)` stores three optional strings. Now: `set_client(ClientInfo)` / `client() -> &ClientInfo` (empty by default), `ClientInfo { label, user_agent: Option<ClientText>, ip: Option<IpAddr> }`; `ClientText` is truncated on a char boundary to 256 bytes. Persisted wire field names are unchanged.

## REMOVED
- FR-005 single-stream wrappers named above.

## Deviations
FR-011 uses a FIFO `finished_streams` in session state instead of a per-stream counter; decode cross-checks it and `active_streams`. Withheld values are absent from the Skeleton.
