---
tags:
  - sdd
  - delta
created: 2026-12-14
status: merged
related:
  - "[[045-priority-stream-planning/spec|spec]]"
  - "[[082-protocol-core-formal-model/spec]]"
---

# Delta: formal-retro-spec

Retro-specification for the Lean verification pilot (Phase 0); no code change. Merged on 2026-12-14 into [[045-priority-stream-planning/spec|spec]].

## MODIFIED
- Overview: `analyze` is not formalized.
- NFR-DET-001 states its no-`preserve_order` assumption.
- Open question 3 no longer mentions a root `Set` for unencodable keys (removed in #698).
