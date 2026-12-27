---
tags:
  - sdd
  - delta
created: 2026-12-27
status: merged
related:
  - "[[075-bench-suite/spec|spec]]"
---

# Delta: hot-path-instruction-gate

Merged into [[075-bench-suite/spec|spec]] on 2026-12-27 (#981, #1021).

## ADDED
- `gungraun_pjs` and `gungraun_client` instruction-count targets, sharing fixtures with the Criterion benches (`benches/common/`).

## MODIFIED
- `http_serve_lifecycle` clients use zero linger.
