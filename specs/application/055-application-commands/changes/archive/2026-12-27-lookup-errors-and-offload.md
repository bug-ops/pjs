---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[055-application-commands/spec|spec]]"
---

# Delta: lookup-errors-and-offload

Issues #995, #996, #998. Merged on 2026-12-27 into [[055-application-commands/spec|spec]].

## MODIFIED
- FR-005. A large `CreateStream` document is decoded (`create_stream_encoded`) and measured on the blocking pool, at most one per permit. Unknown sessions and streams are `NotFound` in every handler; `StartStream` of an unknown stream used to be `Domain(StreamNotFound)`.

## REMOVED
- `CompleteStreamCommand`.
