---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[051-security-limits-and-validated-config/spec|spec]]"
---

# Delta: remove-max-streams-per-session

Issues #778. Merged into [[051-security-limits-and-validated-config/spec|spec]] on 2026-12-06.

## REMOVED
- `SessionLimits::max_streams_per_session` (field, default 100, the three presets and its zero check in `validate`); Open Question 1 no longer lists it. Breaking for configs that serialized the field.

## Deviations
none.
