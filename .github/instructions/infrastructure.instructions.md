---
applyTo: "crates/pjs-core/src/infrastructure/**/*.rs"
---

# Infrastructure Layer Instructions

Concrete implementations of domain ports with thread-safe concurrency.

## Domain Port Implementation

- ALWAYS implement domain port traits (`StreamRepositoryGat`, `EventPublisherGat`, `FrameStoreGat`)
- NEVER leak infrastructure concerns into domain layer
- Use dependency injection for all external dependencies

## Port Implementation Pattern

Implement port methods with `async fn`:

```rust
impl StreamRepositoryGat for GatInMemoryStreamRepository {
    async fn find_session(&self, session_id: SessionId) -> DomainResult<Option<StreamSession>> {
        Ok(self.store.get(&session_id))
    }
    // remaining methods omitted
}
```

## Lock-Free Concurrency

- ALWAYS use `DashMap` for concurrent access (never `Mutex<HashMap>`)
- ALWAYS use `Arc` for zero-copy sharing of immutable data
- NEVER use `Mutex` in hot paths
- NEVER hold locks across await points

```rust
// WRONG - lock held across await
let guard = map.lock().await;
let value = guard.get(&key);
some_async_op(value).await;  // BAD!

// CORRECT - clone and release
let value = {
    let guard = map.lock().await;
    guard.get(&key).cloned()
};
some_async_op(&value).await;
```

## Adapters (`infrastructure/adapters/`)

- `GatInMemoryStreamRepository` - implements `StreamRepositoryGat`
- `InMemoryFrameStore` - implements `FrameStoreGat`
- `InMemoryEventPublisher` - implements `EventPublisherGat`

## HTTP Integration (`infrastructure/http/`)

- Router assembly, shared state, and error mapping in `axum_adapter.rs`
- Route handlers grouped by domain concept in `handlers/{sessions,streams,health,dictionary}.rs`
- Middleware in `middleware.rs`; API key and Bearer token layers in `auth.rs`, verifiers in `auth/`
- Streaming responses (SSE and NDJSON) in `streaming.rs`
- Connection limits and graceful shutdown in `serve.rs` and `shutdown.rs` (`serve_with_limits`, `ShutdownSignal`)
- Prometheus `/metrics` in `metrics.rs` (`metrics` feature)
- No stub middleware or placeholder extension points: an HTTP component either works end to end or does not exist

## WebSocket Integration (`infrastructure/websocket/`)

- Wire protocol and message types in `protocol.rs`; server, client, controller and planner in their own modules
- Every inbound limit (frame size, message rate, sessions per connection, write timeout) is explicit and bounded
- The server drains on the same `ShutdownSignal` as the HTTP listener
- Upgrade authentication (`upgrade.rs`, `ticket.rs`) and client TLS (`tls.rs`): TLS goes through `rustls` with `aws-lc-rs`; `ring` is banned

## Testing

- 60% minimum coverage
- Integration tests with real implementations
- Test concurrency with tokio multi-threaded runtime
- Test lock-free behavior under contention
