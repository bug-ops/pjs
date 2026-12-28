---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[051-security-limits-and-validated-config/spec|spec]]"
---

# Delta: network-limits

Issue #1035. Merged on 2026-12-27 into [[051-security-limits-and-validated-config/spec|spec]].

## REMOVED
- `NetworkLimits` (`connection_timeout_secs`, `max_http_payload_size`), `SecurityConfig::network` and `SecurityConfig::connection_timeout`, which nothing enforced. Breaking. A configuration that still carries the keys loads.

## Deviations
none.
