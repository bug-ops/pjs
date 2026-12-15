---
aliases:
  - JsonData NaN Handling
  - JsonData non-finite floats
tags:
  - sdd
  - spec
  - domain
  - type-safety
created: 2026-04-28
status: implemented
priority: P3
issue: "#176"
pr: "#211"
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
code:
  - crates/pjs-domain/src/value_objects/json_data.rs
  - crates/pjs-domain/tests/json_data_comprehensive.rs
verified: 2026-12-15
---

# Spec 019: JsonData NaN/Infinity Handling

> [!info] Verification (2026-11-15)
> **State: implemented** (Strategy A, constructor guard, plus a defensive serialize-time mapping). Issue #176 CLOSED 2026-04-28; delivered by PR #211 (`346ee77`).
>
> Evidence: `JsonData::float(f64) -> DomainResult<Self>` rejects NaN/infinite with `DomainError::InvalidInput`; `impl From<f64> for JsonData` is removed (CHANGELOG, "BREAKING `JsonData::float(f64)` now returns `DomainResult<Self>`"); the serde `Deserialize` visitor (`visit_f64`) rejects non-finite values; tests `test_json_data_float_nan`, `test_json_data_float_rejects_*` in `crates/pjs-domain/tests/json_data_comprehensive.rs`.
>
> Drift from original spec:
> - Strategy A (constructor guard) was strengthened by #960: `JsonData::Float` holds `FiniteF64`, a validated newtype with `TryFrom<f64, Error = NonFiniteFloat>`, so a non-finite float is unrepresentable, including through deserialization, `From<serde_json::Value>` and the partial parser.
> - `Display` of a float equals `Serialize` (`serde_json` text, `1.0` not `1`) and reparses as `Float` (#961).
> - `JsonData` derives `PartialEq, Eq`; `Hash` stays manual (sorted object keys). `FiniteF64` folds `-0.0` and `0.0` in `Eq` and `Hash`; `get()` keeps the original bits (#921, #960).
> - The second conversion path that mapped NaN to `0` (`JsonAdapter::to_serde_value`) was removed in #460.

## Problem

RFC 8259 section 6 forbids NaN and infinity in JSON numbers. `JsonData::Float` must never carry them, otherwise serialized streams can be invalid or silently corrupted.

## User Stories

- As a library user, I can trust that a `JsonData` built through the public API serializes to valid JSON.
- As a library user, constructing a float from NaN/infinity gives a clear error.

## Functional Requirements

### FR-1 Non-finite floats are rejected at construction
Status: done.
`FiniteF64::try_from(f)` returns `Err(NonFiniteFloat)` unless `f.is_finite()`; `NonFiniteFloat` converts into `DomainError::InvalidInput`. `JsonData::float(f)` returns `Err(DomainError::InvalidInput)` for NaN and infinities. `From<f64>` does not exist.

### FR-2 Deserialization rejects non-finite floats
Status: done. `JsonData`'s `Visitor::visit_f64` returns a custom error for NaN/infinite.

### FR-3 Round-trip test coverage
Status: done. Tests cover finite, zero, negative, and non-finite inputs (`json_data_comprehensive.rs`, and unit tests in `json_data.rs`).

### FR-4 `Display` emits valid JSON for floats
Status: done (#922, #961, #960). `JsonData::Float(FiniteF64)` makes a non-finite value unconstructible. `Display` of a `FiniteF64` equals `serde_json::to_string(&x)` for every finite `x` (`1.0`, `1e300`); the text parses back to the same `f64` bits with `str::parse::<f64>` and deserializes as `Float`, not `Integer`. Strings and object keys are escaped through `serde_json`.

### FR-5 Equality and hash of floats
Status: done (#921, #960). `FiniteF64` equality and hash fold `-0.0` into `0.0`, so `a == b` implies equal hashes, including nested in arrays and objects; NaN does not exist, so `Eq` is reflexive.

## Acceptance Criteria

- [x] `JsonData::float(f64::NAN).is_err()`, same for both infinities; `FiniteF64::try_from` returns `NonFiniteFloat`.
- [x] Finite values (zero, negative, large, small) round-trip.
- [x] `Display` of every finite float equals its `Serialize` text.
- [x] `Float(0.0) == Float(-0.0)` and equal values hash equally.
- [x] `Display` of a finite `Float(1.0)` reparses to `Float` (#961).

## See Also

- [RFC 8259 section 6](https://datatracker.ietf.org/doc/html/rfc8259#section-6)
- [[023-implementation-roadmap/spec|Spec 023 - roadmap]]
- Source: `crates/pjs-domain/src/value_objects/json_data.rs`
