---
aliases:
  - Domain Services Plan
tags:
  - sdd
  - plan
  - domain
created: 2026-11-15
status: partial
related:
  - "[[054-domain-services/spec|spec]]"
code:
  - crates/pjs-core/src/domain/services/validation_service.rs
verified: 2026-11-15
---

# Plan 054: Domain Services (as built)

## Architecture

```mermaid
flowchart LR
  EX[example and tests] --> VS[ValidationService]
  SR[SchemaRepository infra, store only] -.no call.-> VS
  VS --> SCH[Schema and JsonData pjs-domain]
```

## Design decisions
- `ValidationService` holds the regex cache as instance state (`DashMap<String, Arc<Regex>>`); one service instance per registry shares compiled patterns.
- First-error semantics keep validation O(n) and bounded; `AllOf` is the only combinator that aggregates.

## Public API surface
`pjson_rs::ValidationService` (crate root). The orchestrator types were removed (#807).

## Contracts

| Function | Preconditions | Postconditions | Undefined or caller-risk |
|---|---|---|---|
| `ValidationService::validate` | none | `Ok` iff data satisfies schema within depth limit | pattern ignored without feature `schema-validation` |
| `with_max_pattern_length(n)` | feature on | stored `min(n, 8 KiB)` | none |

## Testing strategy
- Unit: 28 tests in `validation_service.rs` (each schema kind, depth, pattern limits, cache bound, realistic pattern corpus).
- Integration: `tests/schema_validation_integration.rs`; example `examples/schema_validation_demo.rs`.
- No fuzz target for `ValidationService`.

## Security notes
Regex DoS controls (FR-003), depth bound (FR-007). Error values embed the pattern and offending value; both are bounded by the pattern-length check, the value is not truncated.
