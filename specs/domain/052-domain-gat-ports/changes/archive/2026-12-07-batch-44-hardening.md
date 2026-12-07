---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[052-domain-gat-ports/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #829, #843, #845, #855, #859, #861. Merged on 2026-12-07 into [[052-domain-gat-ports/spec|spec]].

## ADDED
- FR-016 `SortOrder` is one domain type (serde, aliases `asc`/`desc`), re-exported by `application::queries`.
- FR-017 `SessionQueryCriteria::matches(&self, &StreamSession) -> bool` shall be the only implementation of the criteria rules; it is pure. Adapters and `test_support` call it.
- FR-018 `DictionaryStore::wants_samples(SessionId) -> bool`: synchronous, cheap, non-blocking; shall not create per-session state or refresh its TTL; may return true spuriously and shall never return false while the store would still train. `DictionaryStore::evict_session(SessionId)` frees the session's dictionary and corpus.

## MODIFIED
- FR-003. Was: six atomic methods including `create_stream_patch_frames_atomic`. Now: seven; that one is renamed `generate_stream_frames_atomic` (plan outside the lock, commit of the full frame sequence under it) and `cancel_stream_atomic` is added.
- FR-013. Was: methods `get_dictionary` and `train_if_ready`. Now: also the two of FR-018; the port stays `Arc<dyn DictionaryStore>`.
- FR-014. Add `MAX_FRAMES_PAGE_SIZE = MAX_FRAMES_PER_REQUEST + 2` (Skeleton and Complete) and `MAX_FINISHED_STREAMS_PER_SESSION = 100`.

## Deviations
`stream_exists` added to `StreamRepositoryGat`; `max_frames` is `NonZeroUsize`.
