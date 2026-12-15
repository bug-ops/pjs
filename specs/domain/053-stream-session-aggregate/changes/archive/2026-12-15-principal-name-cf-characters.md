---
tags:
  - sdd
  - delta
created: 2026-12-15
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: principal-name-cf-characters

Issue #964. Merged on 2026-12-15 into [[053-stream-session-aggregate/spec|spec]].

## MODIFIED
- FR-013. Was: `PrincipalName` rejects Cc, U+2028/U+2029 and the bidirectional formatting characters. Now: it also rejects every other Unicode Cf format character (Unicode 16.0, explicit table) except U+200C ZWNJ and U+200D ZWJ; error stays `InvalidPrincipalName::ControlCharacter`. The static table is refreshed on Unicode upgrades; confusable and homoglyph policy is out of scope.
