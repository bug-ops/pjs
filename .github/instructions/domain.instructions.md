---
applyTo: "crates/pjs-core/src/domain/**/*.rs"
---

# Domain Layer Instructions

Pure business logic with zero external dependencies. Entities, value objects and events live in `crates/pjs-domain/` (WASM-compatible, re-exported through `crates/pjs-core/src/domain/`); aggregates, ports, services and validated config types live in `crates/pjs-core/src/domain/`. These rules apply to both locations.

## Absolute Constraints

- NEVER import from `application/` or `infrastructure/` modules
- NEVER use `serde_json::Value` - use `JsonData` value object instead
- Floats in `JsonData` are `FiniteF64`; never introduce a path that admits NaN or infinity
- JSON paths, patch planning, skeletons and reconstruction are modeled in `formal/`; a behavior change must keep the Lean model and `pjs-formal-tests` in step (see CONTRIBUTING.md, Formal Gates)
- NEVER use external I/O (network, filesystem, database)
- NEVER use `tokio::spawn` or runtime-specific async primitives

## Value Objects (`pjs-domain/src/value_objects/`)

- ALWAYS immutable after creation
- ALWAYS implement `Clone`, `Debug`, `PartialEq`, `Eq`
- ALWAYS use newtype pattern for type safety (`SessionId`, `Priority`)
- ALWAYS validate in constructor, never after creation (`Priority::new` rejects zero; config limits use validated newtypes)
- ALWAYS make illegal states unrepresentable: prefer enums and newtypes over flags and bare primitives

## Domain Services (`pjs-core/src/domain/services/`)

- Pure functions operating on domain types only
- No side effects (logging, metrics, I/O)
- Dependency injection via GAT-based ports
- Return `DomainResult<T>` for errors

## Ports (Traits) (`pjs-core/src/domain/ports/`)

Async ports are declared with the `gat_port!` macro, which turns `async fn` into a method returning `impl Future<Output = DomainResult<T>> + Send` (no boxing, no associated future types):

```rust
gat_port! {
    pub trait StreamRepositoryGat {
        async fn find_session(&self, session_id: SessionId) -> Option<StreamSession>;
    }
}
```

## Domain Events (`pjs-domain/src/events/`)

- Immutable after creation
- Named in past tense (`SessionCreated`, `StreamStarted`)

## Testing

- 80% minimum coverage required
- Unit tests in same file or `tests/` module
- Property-based tests for value objects using proptest
- No mocks needed - pure functions
