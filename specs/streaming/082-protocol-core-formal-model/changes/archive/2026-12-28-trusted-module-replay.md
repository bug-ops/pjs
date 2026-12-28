---
tags:
  - sdd
  - delta
created: 2026-12-28
status: merged
issue: 1065
related:
  - "[[082-protocol-core-formal-model/spec|spec]]"
---

# Delta: kernel replay of the trusted modules

Merged into [[082-protocol-core-formal-model/spec|spec]] on 2026-12-28 (#1065).

## ADDED
- `formal/scripts/Verify.lean` replays the modules of the sealed build in the kernel on top of their dependencies, and checks the exported proofs against that environment. This holds for the L2 gate and for `check-axioms.sh` (L3). Dependencies are loaded as built.
- The replay skips unsafe and partial constants, so the L2 gate also rejects such a declaration of a model or statement module that states `@f = @g` (a `local csimp` rule on it is not stored), and a stored `csimp` rule of these modules that no safe theorem states.

## MODIFIED
- Known Risk: the limit "the model and statement modules are not replayed" is removed. Recorded instead: code in those modules still runs in the sealed build on the verify runner, which only the human approval guards.
