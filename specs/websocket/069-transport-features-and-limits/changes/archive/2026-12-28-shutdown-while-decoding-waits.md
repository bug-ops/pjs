---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[069-transport-features-and-limits/spec|spec]]"
---

# Delta: shutdown-while-decoding-waits

Merged on 2026-12-28 into [[069-transport-features-and-limits/spec|spec]].

## ADDED
- A shutdown ends the wait of a text frame for a decoding permit and closes the connection with 1001.
