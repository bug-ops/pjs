---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[063-http-streaming-negotiation/spec|spec]]"
---

# Delta: response-memory-limits

Merged on 2026-12-28 into [[063-http-streaming-negotiation/spec|spec]].

## MODIFIED
- FR-001. The page is encoded before the response starts, under the permits of `GET .../frames` and the response budget; the frames are released, chunks stay one frame each (larger frames are split at 64 KiB), and the route answers 503 when the budget has no room. Clients receive nothing until the page is encoded.
- FR-004. The route no longer goes through `BatchFrameStream::into_stream`; the wire bytes are unchanged.
