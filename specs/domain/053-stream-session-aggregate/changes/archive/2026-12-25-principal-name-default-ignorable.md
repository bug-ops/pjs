---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
related:
  - "[[053-stream-session-aggregate/spec|spec]]"
---

# Delta: principal-name-default-ignorable

Issue #968. Merged on 2026-12-25 into [[053-stream-session-aggregate/spec|spec]].

## MODIFIED
- FR-013. Was: `PrincipalName` rejects Cc, U+2028/U+2029 and Cf (Unicode 16.0) except U+200C and U+200D. Now: it also rejects every other `Default_Ignorable_Code_Point` (Unicode 18.0), with the same error. Breaking: names with an emoji or Mongolian variation selector, an ideographic variation sequence or a Hangul filler are refused for token `sub` and `iss`, API key owner names and stored sessions.
