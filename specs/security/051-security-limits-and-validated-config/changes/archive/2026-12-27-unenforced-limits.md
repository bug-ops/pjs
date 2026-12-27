---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[051-security-limits-and-validated-config/spec|spec]]"
---

# Delta: unenforced-limits

Issue #1026. Merged on 2026-12-27 into [[051-security-limits-and-validated-config/spec|spec]].

## REMOVED
- `NetworkLimits::max_websocket_frame_size` and its two checks in `validate`. `RateLimitConfig::max_frame_size` is the enforced cap. Breaking.
- `SessionLimits` and `SecurityConfig::sessions`. Breaking. A configuration that still carries the keys loads.
- `LimitKind::WebSocketFrameSize` and `SessionIdViolation::{TooShort, TooLong, InvalidCharacter}`. Breaking.

## Deviations
none.
