---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: decoding-memory-limit

Merged on 2026-12-28 into [[053-stream-session-aggregate/spec|spec]].

## MODIFIED
- FR-003. Old: a session refuses a document by stream count and retained bytes only. New: it also refuses, with `InvalidInput`, a document whose deserialization would be charged more than `MAX_DESERIALIZE_BYTES`, although its current form fits the session bound (for example an array of 2,200,000 integers built without spare capacity).
- FR-003. Frames built from an accepted document are decoded without that limit (044 FR-044-002).
