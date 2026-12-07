---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[017-axum-error-http-status-mapping/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #863. Merged on 2026-12-07 into [[017-axum-error-http-status-mapping/spec|spec]].

## MODIFIED
- FR-006. Was: `Domain` -> 500 except `InvalidInput` -> 400. Now: `InvalidStateTransition`, `InvalidStreamState`, `InvalidSessionState`, `ConcurrencyConflict`, `TooManyStreams` -> 409; `SessionNotFound`, `StreamNotFound`, `NotFound` -> 404; `InvalidInput`, `InvalidPriority`, `InvalidPath`, `ValidationError` -> 400; all others (including `InvalidFrame`) -> 500.
- FR-009. `DomainError` is non-exhaustive, so every current variant has an explicit arm and a `_ => 500` arm exists.

## Deviations
none.
