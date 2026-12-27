---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[039-partial-json-jiter-parser/spec|spec]]"
---

# Delta: delimiters-and-jiter-021

Issues #1006, #1007. Merged on 2026-12-27 into [[039-partial-json-jiter-parser/spec|spec]].

## MODIFIED
- FR-039-001. `jiter` workspace version is `0.21`.
- FR-039-004. Was: `Expected{List,Object}CommaOrEnd` were tolerated as truncation and the rest of the input was dropped. Now: a missing or wrong delimiter is `Error::InvalidJson`.
- FR-039-004. A closed string with an incomplete UTF-8 sequence is `Error::InvalidJson`; `jiter` 0.19 dropped the bytes and reported a complete parse.
- FR-039-004. Correction: `1.` and `1e` at the end of the input are truncation, not errors (behavior unchanged).

## Deviations
none.
