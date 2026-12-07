---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[051-security-limits-and-validated-config/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #821, #854, #860. Merged on 2026-12-07 into [[051-security-limits-and-validated-config/spec|spec]].

## MODIFIED
- FR-001. Removed inert fields: `sessions.session_timeout_secs`, `sessions.max_session_data_size`, `network.max_concurrent_connections`, `network.max_requests_per_second`, `network.rate_limiting`, `network.compression_bomb`, `buffers.max_pool_size`. The `RateLimitConfig` and `CompressionBombConfig` types used directly by their components stay.
- FR-003. Validation no longer checks the removed fields (including the `max_session_data_size <= max_total_memory` cross-check).
- FR-005/FR-006. `DepthTracker` is no longer a consumer or enforcement point.
- FR-009. The "partial" status caused by unread fields is resolved for the fields above.
- FR-010. `SessionLimits::session_timeout` is removed.

## REMOVED
- FR-008 `DepthTracker`.

## Deviations
`RateLimitingConfig` and `CompressionBombConfig::validate` removed as dead code.
