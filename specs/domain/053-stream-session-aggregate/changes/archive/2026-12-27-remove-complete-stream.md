---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: remove-complete-stream

Issue #1025. Merged on 2026-12-27 into the spec.

## REMOVED
- `StreamSession::complete_stream`: a stream completes only through `complete_delivery`.
