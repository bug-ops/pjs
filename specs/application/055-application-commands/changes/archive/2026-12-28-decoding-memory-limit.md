---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
related:
  - "[[055-application-commands/spec|spec]]"
---

# Delta: decoding-memory-limit

Merged on 2026-12-28 into [[055-application-commands/spec|spec]].

## MODIFIED
- FR-005. Old: a large `CreateStream` job takes one document permit. New: a job that decodes its input takes a share of the permits weighted by the memory the input may decode to; an already decoded command still takes one.
