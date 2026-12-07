---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[058-event-metrics-dictionary-adapters/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #836, #855, #859. Merged on 2026-12-07 into [[058-event-metrics-dictionary-adapters/spec|spec]].

## MODIFIED
- FR-002. Was: events converted and stored with `rayon::into_par_iter`, callbacks in unspecified order. Now: a sequential loop; callbacks run on the caller's thread in batch order. `rayon` is not a dependency of `pjson-rs`.
- FR-007. `InMemoryDictionaryStore` implements `wants_samples` (false once a dictionary exists; reads without inserting) and `evict_session` (releases the corpus bytes). `NoopDictionaryStore::wants_samples` is false.
- FR-008. Eviction also happens explicitly on session close, not only by TTL.

## Deviations
none.
