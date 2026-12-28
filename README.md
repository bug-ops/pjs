<div align="center">

# PJS — Priority JSON Streaming

**Send the JSON your UI needs first. Stream the rest.**

[![Crates.io](https://img.shields.io/crates/v/pjson-rs)](https://crates.io/crates/pjson-rs)
[![docs.rs](https://img.shields.io/docsrs/pjson-rs)](https://docs.rs/pjson-rs)
[![CI](https://img.shields.io/github/actions/workflow/status/bug-ops/pjs/ci.yml?branch=main&label=build)](https://github.com/bug-ops/pjs/actions)
[![codecov](https://codecov.io/gh/bug-ops/pjs/branch/main/graph/badge.svg)](https://codecov.io/gh/bug-ops/pjs)
[![Rust](https://img.shields.io/badge/rust-1.100%2B-orange)](#status)
[![MSRV](https://img.shields.io/crates/msrv/pjson-rs?label=MSRV%20%28pjson-rs%29)](https://crates.io/crates/pjson-rs)
[![License](https://img.shields.io/crates/l/pjson-rs)](#license)

</div>

![Animation: plain JSON shows a spinner until the last byte of a 1.7 MB response, PJS shows 7 of 8 values after 2 KB](docs/assets/01-why-pjs.svg)

A large JSON response is all-or-nothing: the client renders only after the last byte arrives. PJS splits one document into a **skeleton** plus prioritized **patches**, so the UI shows meaningful content after the first frames while the heavy tail streams in the background.

It is the same breadth-first idea behind the React Server Components wire format and GraphQL's `@defer`/`@stream` — packaged as a small, framework-agnostic protocol: plain-JSON frames, path-addressed patches, HTTP and WebSocket transports. Rust core, WebAssembly client (about 127 KB gzipped, 101 KB Brotli).

## How it works

### 1 · Encode

The server derives a skeleton (full structure, empty values), assigns each value a priority (`1–255`), and splits the document into frames.

![Animation: each value of a document gets a priority, then leaves as a skeleton and patch frames in priority order](docs/assets/02-encoding.svg)

### 2 · Stream

Frames go out in priority order over HTTP (SSE or NDJSON) or WebSocket. Every frame is plain JSON. On the WebSocket transport, a patch frame carries `[op, path, argument]` triples, where `path` is an array of segments and `op` is one of `set`, `merge`, `append` or `append_str`:

```json
{
  "type": "StreamPatch",
  "data": {
    "session_id": "00000000-0000-4000-8000-000000000001",
    "frame_id": 1,
    "priority": 100,
    "patches": [
      ["set", ["user", "id"], 12345],
      ["set", ["user", "name"], "Alice"]
    ],
    "is_complete": false
  }
}
```

Large arrays rank lower, so they never block critical data. With WebSocket patch framing they are also split into `append` batches.

### 3 · Reassemble

The client applies each patch to its local tree and re-renders immediately. Apply, render, repeat — no custom parser required on the consuming side.

![Animation: each frame sets one path in the client document and the matching part of the UI renders](docs/assets/03-reassembly.svg)

## Why bother

![Step chart of values on screen against bytes received: PJS reaches 7 of 8 at 1,985 bytes, plain JSON stays at 0 until 1.74 MB](docs/assets/04-perceived-latency.svg)

Nearly the same bytes (+0.13% in this capture), same bandwidth — only the *order* changes. Layout appears with the skeleton, critical fields right after, heavy tails last. On slow links that is the difference between staring at a spinner and using the page. The protocol's design target is a 5–10× reduction in *perceived* latency for large payloads (see the [specification](docs/architecture/SPECIFICATION.md)); bytes-on-wire stay roughly the same.

## Quick start

### Rust server (Axum)

```toml
[dependencies]
pjson-rs = "0.11"
```

```rust
use std::sync::Arc;

use pjson_rs::infrastructure::http::{PjsAppState, create_pjs_router};
use pjson_rs::infrastructure::{GatInMemoryStreamRepository, InMemoryEventPublisher};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let app_state = PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    );
    let app = create_pjs_router().with_state(app_state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    axum::serve(listener, app).await?;
    Ok(())
}
```

This router has no authentication and is for local development. See [SECURITY.md](SECURITY.md#recommended-configuration) before you deploy.

### Browser (WebAssembly)

```bash
npm install @pjson/wasm
```

```js
import init, { PriorityStream } from '@pjson/wasm';

await init();
const stream = new PriorityStream();

stream.onFrame((frame) => {
  if (frame.priority >= 80) {
    updateUI(JSON.parse(frame.payload)); // critical data — render now
  }
});
stream.onComplete((stats) => console.log(`${stats.totalFrames} frames in ${stats.durationMs} ms`));

stream.start(json);
```

> [!TIP]
> See it side by side: `cargo run --example simple_priority_demo`, or the [browser demo](crates/pjs-wasm/demo) with transport switching and live metrics. Node.js usage and building WASM from source are covered in [`crates/pjs-wasm`](crates/pjs-wasm).

## When to use it — and when not

**Good fit**

- One endpoint returns a large document (hundreds of KB and up) and time-to-first-render matters: dashboards, feeds, catalogs, trading screens.
- Clients on slow or unstable networks — mobile first of all.
- A REST/JSON stack where adopting GraphQL or React Server Components is not on the table.

**Skip it**

- Payloads are small. Plain JSON over HTTP/2 is already fine.
- You are on RSC, or on GraphQL with `@defer`/`@stream` — you get this at the framework layer.
- The document can simply be paginated or split into separate endpoints. Do that instead.

## How it compares

|  | **PJS** | RSC wire format | GraphQL `@defer`/`@stream` | NDJSON / SSE |
|---|---|---|---|---|
| Stack | any | React | GraphQL | any |
| Transport | HTTP (SSE, NDJSON), WS | HTTP | HTTP multipart | HTTP |
| Unit of delivery | path-addressed patches | component props | fragments / list items | independent lines |
| Explicit priorities | ✅ `1–255` per value | implicit (`Suspense`) | per directive | — |
| Falls back to plain JSON | ✅ content negotiation | — | — | n/a |

## Performance

Two different questions:

- **Protocol value — time to first usable render.** This is what PJS exists for; the chart above counts bytes in frames captured from the HTTP transport, not time. An end-to-end TTFR benchmark (throttled network, plain JSON vs PJS) is the headline number we are building next.
- **Implementation cost — serialization and dispatch.** Streaming responses are serialized with `sonic-rs` (SIMD, runtime CPU dispatch), and async ports use static dispatch through return-position `impl Trait` in traits instead of `async_trait` virtual calls. Benchmarks: `cargo bench -p pjs-bench`.

## Security

Streaming parsers are a DoS surface, so limits are on by default: max document size and nesting depth, bounded array/object cardinality, checked arithmetic, and 4-layer decompression-bomb protection. All limits are configurable per stream.

<details>
<summary>Default limits</summary>

| Limit | Default |
|---|---|
| Max JSON size | 10 MB |
| Max nesting depth | 64 |
| Max array elements / object keys | 10 000 |
| Max RLE run | 100 000 items |
| Max delta-array size | 1 000 000 elements |
| Max decompressed size | 10 MB |

```js
const security = new SecurityConfig().setMaxJsonSize(5 * 1024 * 1024).setMaxDepth(32);
stream.setSecurityConfig(security);
```

</details>

## Feature flags

Defaults cover the common server + browser path; everything else is opt-in.

<details>
<summary>All flags</summary>

| Feature | Description | Default |
|---|---|---|
| `simd-auto` | No effect; kept for compatibility (`sonic-rs` dispatches at runtime on its own) | ✅ |
| `simd-avx512` | x86_64 only; enables `sonic-rs/avx512` for response serialization; needs `-C target-cpu=native`; no effect without `http-server` | — |
| `schema-validation` | Schema validation engine | ✅ |
| `compression` | zlib/gzip/brotli/zstd with per-session dictionaries | ✅ |
| `partial-parse` | Streaming partial JSON parsing (`jiter`) | — |
| `http-server` | Axum server with the `/pjs/*` REST routes | ✅ |
| `http-auth-jwt` | JWT middleware via `jsonwebtoken` (HMAC; classical signatures by opt-in) | — |
| `http-auth-ml-dsa` | Post-quantum JWT verifier and issuer (ML-DSA-44/65/87, RFC 9964); independent of `http-auth-jwt` | — |
| `websocket-server` / `websocket-client` | WebSocket transport | ✅ |
| `mimalloc` | mimalloc 3 as global allocator; cannot share a dependency graph with `mimalloc` 0.1 | — |
| `metrics` | Prometheus `/metrics` endpoint (stable Rust): `http_request_duration_seconds` (time to response head) and `http_stream_duration_seconds{format}` (full stream, `ndjson`/`sse`/`binary`) | — |
| `float-roundtrip` | Exact `f64` round-trip in `serde_json` parsing (about 2x cost on float tokens; unifies across the whole build) | — |

> [!NOTE]
> Without `float-roundtrip`, `serde_json` may decode a float 1 ULP away from the exact value (for example in `WsMessage` payloads); enable the feature when bit-exact floats matter.

> [!NOTE]
> The `jemalloc` feature was removed in v0.6.0 — switch to `mimalloc` or the system allocator.

</details>

### Post-quantum token auth

With `http-auth-ml-dsa`, `MlDsaSigningKey` issues ML-DSA-signed JWTs and `MlDsaVerifier` checks them. The verifier implements `TokenVerifier`, so it plugs into `JwtAuthLayer`:

```rust
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::auth::{
    MlDsaAlgorithm, MlDsaSigningKey, MlDsaVerifier, TokenVerifier,
};
use serde_json::json;

let issuer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa65)?;
let token = issuer.sign(&json!({ "sub": "alice", "exp": 4_102_444_800_u64 }))?;

let verifier = MlDsaVerifier::new(issuer.public_key());
assert_eq!(verifier.verify(&token), Ok(PrincipalName::new("alice")?.into()));
# Ok::<(), Box<dyn std::error::Error>>(())
```

`verify` returns a `TokenSubject`: the required `sub` claim and the `iss` claim, if present. Together they own the caller's sessions, so require `iss` when you accept several issuers (see [Bearer Tokens](SECURITY.md#bearer-tokens)). The header `alg` must match the key exactly, `exp` is required, and tokens are capped at 16 KiB. Public keys can also be imported from raw bytes, SPKI DER, or an AKP JWK (`MlDsaPublicKey::new`, JWK import).

With `http-auth-jwt`, `JsonWebTokenVerifier<C>` also requires `sub` and still rejects tokens that do not decode into your claims type `C`. It accepts HMAC algorithms only; RS\*, PS\*, ES\* and EdDSA are always refused because a quantum computer can forge them (use `MlDsaVerifier` for asymmetric keys). It rejects HMAC secrets shorter than RFC 7518 requires: 32 bytes for HS256, 48 for HS384, 64 for HS512 (32 when no algorithm is listed). Both verifiers support key selection by `kid` and runtime rotation.

### Sessions, statistics and frames

- `generate-frames` returns a `Skeleton`, `Patch` frames and a `Complete`, and completes the stream; values below `priority_threshold` are absent.
- `POST /pjs/sessions/{session_id}/streams/{stream_id}/cancel` cancels a stream, and `POST /pjs/sessions/{session_id}/close` closes a session. All routes are listed in the [specification](docs/architecture/SPECIFICATION.md#64-http-stream-lifecycle).
- Stream creation accepts only `{"data": ...}` and rejects unknown fields. A document nested deeper than 64 arrays and objects answers 400.
- The session list, search, get-session and get-stream routes return summaries, without stream documents, configuration or events. Get-session adds `stream_ids`.
- With an auth layer, a session is visible only to the principal that created it. Without one, all callers share all sessions. See [Session Ownership](SECURITY.md#session-ownership).
- `/pjs/stats` is a snapshot of the caller's retained sessions, not a set of lifetime counters.
- A closed or expired session stays readable for 5 minutes, then it is removed with its frames and dictionary and answers 404.
- The in-memory repository holds 10,000 sessions and 1 GiB of stream data by default (`GatInMemoryStreamRepository::with_limits`). A new session or stream above a limit first removes closed and expired sessions without waiting; if that is not enough, the answer is 503 with `Retry-After`.
- A stream is charged an estimate of the memory of its document and frames, which can be many times the JSON size, so documents well below the 10 MiB body limit can be refused (for example about 200,000 small objects). Decoding one document is also limited to 128 MiB of memory, and a larger one answers 400, as does a document whose patch frames would take more than 64 MiB besides the values (long keys above many values). A session retains at most 256 MiB: the oldest finished streams are removed to make room, a document that cannot fit answers 400, and 409 means the active streams leave no room.
- With `compression`, `generate-frames` does not wait for dictionary training: the `dictionary` route can answer 404 for a short time afterwards, and a batch is skipped when training is saturated.
- Read `GET .../frames` after `generate-frames` returns. While a delivery is in flight its frames can already be visible, and they are removed if it fails.
- The responses of `generate-frames`, `frames`, `frames/stream`, the session list, search, `GET /pjs/sessions/{session_id}` and its `dictionary` being sent hold at most 256 MiB together (`PjsAppState::with_max_response_bytes`), so clients that read slowly can use it up. A response without room answers 503 with `Retry-After`; after such an answer to `generate-frames` the frames exist, so read them with `GET .../frames`. `frames/stream` encodes its page before it sends the first byte.
- The request bodies being received, or waiting to be decoded, hold at most 256 MiB together (`PjsAppState::with_max_request_bytes`). Bytes count as they arrive, up to twice the size of a body, whatever its `Content-Length` says. A request without room answers 503 with `Retry-After`; clients that stall in the middle of a body keep their share until the 30 s request timeout.
- One client may hold a quarter of each of these two budgets (`PjsAppState::with_client_budget_divisor`), so it cannot use them up for the others; a body that is all the client holds may be larger. A client is the peer address, IPv6 by /64 prefix, and `X-Forwarded-For` is not read. `serve_with_limits` and `into_make_service_with_connect_info::<SocketAddr>()` report it. Plain `axum::serve(listener, router)` does not, and then no client is limited. Behind a reverse proxy all clients share the proxy's address, and so one quarter: set the divisor to 1 there and limit clients at the proxy.
- The WebSocket server decodes messages above 2 KiB under a shared limit, so large `StreamInit` messages wait for one another, while small messages do not.
- `generate-frames` keeps running if the client disconnects. A second call for the same stream gets 409 while a delivery holds it; a delivery that could not clean up holds it for up to 35 seconds.

### WebSocket client

`PjsWebSocketClient` takes a `ws://` or `wss://` URL, requires the server to select the `pjs.v1` subprotocol, and gives up connecting after 30 seconds by default:

```rust
use pjson_rs::infrastructure::websocket::{PjsWebSocketClient, SecretToken, UpgradeCredential};

fn client(api_key: String) -> Result<PjsWebSocketClient, Box<dyn std::error::Error>> {
    let key = SecretToken::new(api_key)?;
    Ok(PjsWebSocketClient::new("wss://api.example.com/ws")?
        .with_credential(UpgradeCredential::ApiKey(key)))
}
```

`wss` verifies the server against the platform root store; pass `with_trust_roots(TrustRoots::Custom(..))` for a private certificate authority.

`wss` offers the hybrid post-quantum key exchange `X25519MLKEM768` but falls back to a classical one when the server lacks ML-KEM. To refuse such servers, call `with_key_exchange(KeyExchange::RequirePostQuantum)`; see [WebSocket Client TLS](SECURITY.md#websocket-client-tls). Server-side setup is in [WebSocket Authentication](SECURITY.md#websocket-authentication).

## Status

`0.11.x` — the core protocol works end to end (Rust server, WASM browser client, Node.js), CI on Linux/macOS/Windows.

> [!IMPORTANT]
> `pjson-rs` builds on stable Rust 1.100 or newer (MSRV, checked in CI); `pjson-rs-domain` and `pjs-wasm` build on stable Rust 1.89+. `rust-toolchain.toml` selects stable Rust 1.101.0, so contributors get it automatically. Some CI jobs (Miri, fuzzing, formal extraction) install a dated nightly; users of the crates do not need it.

> [!NOTE]
> Pre-`1.0`: the wire format and the API may still change. 0.11 has breaking changes: see [Upgrading from 0.10](#upgrading-from-010) and the [changelog](CHANGELOG.md). The [specification](docs/architecture/SPECIFICATION.md) describes the shipped protocol (`WsMessage` over WebSocket, NDJSON and SSE over HTTP). Feedback on the frame format is the most valuable contribution right now.

### Upgrading from 0.10

**HTTP API**

- Session list, search, get-session and get-stream responses are summaries. Read stream data from the `/frames` routes.
- Servers answer `503` with `Retry-After` when the request or response byte budgets (256 MiB each) are full, or when one client holds more than a quarter of one. Behind a reverse proxy, call `PjsAppState::with_client_budget_divisor(NonZeroUsize::MIN)`; see [Sessions, statistics and frames](#sessions-statistics-and-frames).
- A rejected `POST /pjs/sessions` or `generate-frames` body gets the JSON error envelope, and mistyped JSON is `400` instead of `422`.
- `state=Failed` in session search is a `400`, and the health response no longer lists failed streams.
- Documents are refused when nested deeper than 64 levels, when they decode to more than 128 MiB, or when their patch frames would take more than 64 MiB besides the values.

**Rust API**

- A custom `StreamRepositoryGat` must add `read_session`, `session_state`, `session_stream_ids` and `aggregate_stats`. `find_sessions` is gone: use `find_sessions_by_criteria`.
- An unknown stream is `ApplicationError::NotFound` in every handler.
- `InMemoryFrameStore::with_capacity` takes `NonZeroUsize`; `SessionResponse` and `SessionsResponse` no longer implement `Deserialize`.
- Unused API and unenforced configuration limits are removed, including `Stream::fail`, the `Failed` states, `parser::simd` and `NetworkLimits`. Stored data that holds a `Failed` state or a removed event no longer decodes. The [changelog](CHANGELOG.md) has the full list.

**JavaScript**

- `@pjson/wasm` stops delivery at the first exception from a `PriorityStream` callback and throws it from `start()`.
- `@pjson/node` has an `exports` map: deep imports no longer resolve, and Node ESM needs named imports. See the [client README](crates/pjs-js-client/README.md#websocket-transport).

## Architecture

Workspace crates, one line each: `pjs-domain` (pure protocol logic, WASM-compatible) · `pjs-core` (Rust implementation, HTTP/WebSocket) · `pjs-wasm` (browser/Node bindings) · `pjs-js-client` (TypeScript client) · `pjs-demo` (interactive demo servers) · `pjs-bench` (benchmarks) · `pjs-formal-tests` (differential tests against the Lean reference model in `formal/`, not published). Details in [`docs/architecture`](docs/architecture).

## Contributing

```bash
# rust-toolchain.toml selects stable Rust 1.101.0 automatically
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace --all-features
```

See [CONTRIBUTING.md](CONTRIBUTING.md), which also covers running the CI checks locally with [mise](https://mise.jdx.dev).

## License

Dual-licensed under [Apache-2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.

---

<div align="center">
<sub>PJS — priority-based JSON streaming for interfaces that refuse to wait.</sub>
</div>
