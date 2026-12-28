---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[042-domain-crate-contract-and-value-objects/spec|spec]]"
---

# Delta: decoding-memory-limit

Merged on 2026-12-28 into [[042-domain-crate-contract-and-value-objects/spec|spec]].

## ADDED
- FR-042-009. `JsonData` deserialisation is limited to `MAX_DESERIALIZE_BYTES` (128 MiB) of heap per call; the constant is public and re-exported at the crate root. It applies to every deserialisation, a persisted session included.
- FR-042-009. A frame payload has no memory limit and a nesting limit of 67 (the 64 of a document plus the patch envelope).
- `SourceDocument::deserialized_bytes` reports the charge of a document in advance, so a host can refuse what it could not read back.

## MODIFIED
- NFR-SEC-042-001. Old: bounded in depth and pre-allocation. New: also in the charged memory of the decoded value.
- FR-042-009. Old: arrays are pre-allocated from `size_hint`. New: they grow from empty, so the charge does not depend on the format.
