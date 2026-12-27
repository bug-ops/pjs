---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[056-application-queries-dto/spec|spec]]"
---

# Delta: query-summaries

Response shape of the session and stream queries. Merged on 2026-12-28 into [[056-application-queries-dto/spec|spec]].

## ADDED
- FR-012 Session and stream summaries. The session and stream query responses shall hold summaries, never the domain entities, so their size does not depend on stream documents, configuration, metadata or events. `SessionSummary`: `id`, effective `state`, `max_concurrent_streams`, `stats`, `stream_count`, `created_at`, `updated_at`, `expires_at`, `completed_at` and the capped `ClientInfo` inline (`client_info`, `user_agent`, `ip_address`). `StreamSummary`: `id`, `session_id`, `state`, `stats`, `created_at`, `updated_at`, `completed_at`. A session page carries no per-stream data. Code: `dto/session_dto.rs`.

## MODIFIED
- FR-001. Was: `SessionResponse`, `StreamResponse` with no listed fields. Now: `SessionResponse { session, stream_ids }`, `StreamResponse { stream }`.
- FR-003. Added: `SessionResponse` carries a `SessionSummary` and the retained stream ids.
- FR-003a. Was: "Session responses omit `owner` (#824)." Now: "Session summaries have no `owner` (#824)."
- FR-006. Added: the response is a `StreamSummary`.
- NFR (serialize only). Was: `SessionResponse` and `SessionsResponse`. Now: also `SessionSummary`.

## REMOVED
- The `session` objects no longer hold `config`, `streams`, `finished_streams`, `pending_events`; `stream` objects no longer hold `config`, `next_sequence`, `source_data`, `metadata`.
- Open question on domain entities embedded in the responses.
