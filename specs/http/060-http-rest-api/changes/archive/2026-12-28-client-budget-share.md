---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[060-http-rest-api/spec|spec]]"
---

# Delta: client-budget-share

Merged on 2026-12-28 into [[060-http-rest-api/spec|spec]].

## ADDED
- FR-005. One client (peer address) may hold a quarter of the response budget and of the request budget unless a body is all it holds; `with_client_budget_divisor` changes the part, 1 removes it.
