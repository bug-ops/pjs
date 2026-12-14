---
tags:
  - sdd
  - delta
created: 2026-12-14
status: merged
related:
  - "[[042-domain-crate-contract-and-value-objects/spec|spec]]"
  - "[[082-protocol-core-formal-model/spec]]"
---

# Delta: formal-retro-spec

Retro-specification for the Lean verification pilot (Phase 0); no code change. Merged on 2026-12-14 into [[042-domain-crate-contract-and-value-objects/spec|spec]].

## ADDED
- FR-042-014 `JsonPath` round-trip laws (formal, target L1).

## MODIFIED
- FR-042-010. Added: `==` differs from the protocol equality for `±0.0` and NaN; `±0.0` hash mismatch listed under Open Questions.
- FR-042-011. Was: round-trip stated inline; escaping described as `serde_json` canonical. Now: normative escape table; round-trip moved to FR-042-014.
