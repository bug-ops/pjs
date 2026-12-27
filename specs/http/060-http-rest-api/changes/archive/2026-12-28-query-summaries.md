---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: query-summaries

Response shape of the session and stream read routes. Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## MODIFIED
- FR-005. Was: "`GET` stream and session JSON returns `"source_data": null` for finished streams and never includes the session owner." Now: "`GET` session list, search, session and stream return summaries ([[056-application-queries-dto/spec|056]] FR-012) without stream documents, configuration, events or the session owner; `GET .../{session_id}` adds `stream_ids`. Stream data is read from the frame routes."
