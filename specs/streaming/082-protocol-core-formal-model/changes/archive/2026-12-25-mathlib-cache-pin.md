---
tags:
  - sdd
  - delta
created: 2026-12-25
status: merged
issue: 947
related:
  - "[[082-protocol-core-formal-model/spec|spec]]"
  - "[[078-ci-pipeline/spec]]"
---

# Delta: pinned Mathlib cache and nightly manifest

Merged into [[082-protocol-core-formal-model/spec|spec]] on 2026-12-25 (#947, #925).

## MODIFIED
- Trusted base of FR-082-004 and Known Risk: the accepted risk of unverified Mathlib `.olean` files is replaced by a SHA-256 pin, trust on first use, checked before unpacking. The dated nightly's whole channel manifest is pinned too, checked before installing from a local mirror. Other Rust toolchains of CI and release stay unpinned (#978); `formal-extract` is still exposed through the unpinned `1.100`.
- Out of scope and Open Questions: TypeScript `Set` conformance is checked by the shared patch cases of spec 073, not by the Lean oracle.
