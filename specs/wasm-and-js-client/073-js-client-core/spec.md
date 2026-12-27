---
aliases:
  - JS client core
  - pjs-js-client transports and reconstruction
tags:
  - sdd
  - spec
  - typescript
  - client
created: 2026-11-15
status: partial
priority: P2
related:
  - "[[074-js-client-wasm-integration/spec]]"
  - "[[020-ts-client-wasm-api-sync/spec]]"
  - "[[022-ci-js-client-enforcement/spec]]"
  - "[[070-wasm-bindings-api/spec]]"
issue: "#178"
code:
  - crates/pjs-js-client/src/core/client.ts
  - crates/pjs-js-client/src/core/frame-processor.ts
  - crates/pjs-js-client/src/core/json-reconstructor.ts
  - crates/pjs-js-client/src/transport/base.ts
  - crates/pjs-js-client/src/transport/http.ts
  - crates/pjs-js-client/src/transport/sse.ts
  - crates/pjs-js-client/src/transport/websocket.ts
  - crates/pjs-js-client/src/types/index.ts
  - crates/pjs-js-client/src/utils/index.ts
  - crates/pjs-js-client/src/index.ts
verified: 2026-12-07
---

# Spec 073: TypeScript client core (client, transports, reconstruction)

Part of [[MOC-specs]]; see [[constitution]].

> [!info] Verification (2026-11-15)
> Partially implemented: HTTP/SSE/WebSocket transports, event-driven `PJSClient`, frame validation and JSON reconstruction exist and are unit/integration tested. Several config options are accepted but unused, and the HTTP/SSE transports speak the shipped REST routes (FR-011, #735). Evidence: `crates/pjs-js-client/src/**`, `tests/core/*`, `tests/integration/full-stream.test.ts`, `tests/utils/utils.test.ts`; issues #178 (API mismatch, closed) and #180 (CI, closed).

## Overview

**Problem.** Browser and Node.js apps need to consume a PJS stream and render partial data as it arrives.

**Goal.** An event-emitting `PJSClient` that connects through a pluggable `Transport`, validates frames, rebuilds JSON progressively from a skeleton plus patches, and reports progress and statistics.

**Out of scope.** WASM-backed local streaming ([[074-js-client-wasm-integration/spec]]); server routes.

## User Stories

- As a front-end developer I call `client.stream(endpoint, { onRender })` and re-render on every frame.
- As a developer I listen to typed events (`skeleton_ready`, `patch_applied`, `stream_complete`, ...).
- As a developer I choose HTTP NDJSON, SSE or WebSocket by config.

## Functional Requirements

### FR-001 Configuration normalisation
`new PJSClient(config)` shall throw `PJSError(ConfigurationError)` when `baseUrl` is empty, strip a trailing slash, and default: `transport` HTTP, `sessionId` `''`, `headers` `{}`, `timeout` 30000 ms, `debug` false, `priorityThreshold` `Priority.Background`, `maxStreamBytes` 16 MiB, `stateDelivery` `'live'`.
Code: `client.ts::validateAndNormalizeConfig`.
Status: done (but see FR-012).

### FR-002 Transport selection
`TransportType` is `'http' | 'websocket' | 'sse' | 'wasm'`. The client shall instantiate `HttpTransport`, `WebSocketTransport`, `SSETransport` or `WasmBackend` (a static import, #879) accordingly and throw `ConfigurationError` otherwise. The WASM branch loads `WasmBackend` through a CommonJS `require('../transport/wasm-backend.js')`.
Code: `client.ts::createTransport`.
Status: done; WASM path see [[074-js-client-wasm-integration/spec]].

### FR-003 Connect / disconnect
`connect()` shall reject with `ConnectionError` if already connected, call `transport.connect()`, store `sessionData.sessionId || config.sessionId`, and emit `connected`. `disconnect()` is a no-op when not connected; otherwise it disconnects the transport, clears stream stats, and emits `disconnected`; on HTTP and SSE it first posts `.../close`, best effort, bounded by `min(timeout, 5000)` ms. Both emit `error` with a context string on failure.
Code: `client.ts`.
Status: done.

### FR-004 stream()
`stream<T>(endpoint, options)` shall auto-connect, generate a stream id (`stream_<ms>_<random>`), register a `StreamStats` record, and resolve with the reconstructed JSON on the first `Complete` frame, or reject with a `PJSError`: `ValidationError` for an invalid frame, `ProtocolError` for a patch before a skeleton or processing failure, `TimeoutError` after `options.timeout || config.timeout`, or the transport error. Each call owns a private `JsonReconstructor`. On HTTP and SSE a stream resolves only after a server Complete frame and `frame_count` frames; a body without a leading Skeleton, a short or unparsable one rejects with `ConnectionError`; a stream that fails or is stopped before `generate-frames` succeeds is cancelled on the server (best effort).
Code: `client.ts::stream`, `processStream`.
Status: done.

### FR-005 Events and callbacks
`stateDelivery` (#746) selects the per-frame state handed to `onRender` and `skeleton_ready`/`patch_applied` listeners: `'live'` (default) passes the reconstructor's own state without a copy, typed `DeepReadonly<JsonValue>` (read-only, not to be kept across frames); `'snapshot'` passes an independent deep clone per frame. The value `stream()` resolves with, and the `stream_complete`/final `onRender` data, is one clone taken at the Complete frame. `ProgressInfo` has `framesReceived`, `totalFrames?`, `elapsedTime`, `prioritiesReceived`, `completionPercentage?`; `bytesReceived` was removed (#766), and `framesReceived` equals `totalFrames` at completion when the transport sets `total_frames` to skeleton + patch + Complete frames.
Per frame the client shall emit `frame_received`; for a skeleton `skeleton_ready` and `onRender(data, {priority, isComplete:false, progress})`; for a patch frame one `patch_applied` (first patch only; the payload also carries `appliedPatches` and `skippedPatches`) and `onRender`; for the complete frame `stream_complete`, final `onRender` with `isComplete:true`, and `progress_update`/`onProgress`. `PJSEvent.Error` has a default no-op listener so unhandled errors do not crash the process.
Code: `client.ts`, `types/index.ts` (`PJSEvent`, `PJSEventData`).
Status: done.

### FR-006 Statistics
The client shall track per stream: total frames, priority distribution, time to first frame/skeleton/completion, and frames per second. Statistics of finished streams are kept FIFO, at most 100 (#873). `throughputMbps` and `memoryStats` are initialised to 0 and not updated.
Code: `client.ts`; `getStreamStats()`.
Status: partial.

### FR-007 Frame validation
`FrameProcessor.validateFrame` shall return `{isValid, errors}`: frame must be an object with a known `frame_type` (`Skeleton|Patch|Complete|Error`), integer `priority` in 1..=255 (the protocol range, #1001), skeleton requires `payload`, patch requires non-empty `payload.patches` with each patch having a path accepted by the shared path scanner `isValidJsonPath` (grammar below) and `operation` in `set|append|merge|delete|append_str`; `set` and `append` require a `value` (#979).
Code: `frame-processor.ts`; `utils/index.ts::validateFrame` is a second, looser type guard.
Status: done.

### FR-008 Frame sequencing state machine
`FrameProcessor.processFrame` shall reject (as `ProtocolViolation`) frames after completion, a patch before the skeleton, a duplicate skeleton, and a patch whose priority exceeds the previous patch's. `PJSClient` does not call it.
Code: `frame-processor.ts`.
Status: implemented but unused by the client (tested in `tests/core/frame-processor.test.ts`).

### FR-009 JSON reconstruction
`JsonReconstructor` shall: `processSkeleton` (deep clone payload; reject a second call), `applyPatch` (per patch: path `$` addresses the root, where `set` replaces the state with a deep clone of the value and `merge` shallow-merges a plain-object value into a plain-object root (any other root or value is skipped), while `append` pushes onto an array root (scalar once, array spread; any other root is skipped), `append_str` concatenates a string onto a string root, and `delete` at the root is skipped; every other path must match the grammar below; a patch whose path length plus value depth exceeds `MAX_PATCH_PATH_DEPTH` (128), tested by the iterative level-order `exceedsPatchDepth(pathLength, value)` in `core/json-path.ts`, is skipped and counted in `skippedPatches` on every transport (#780, #817); `processSkeleton` returns `success:false` for a payload deeper than the same bound; operations `set`, `append` (push scalar or spread array onto an existing array target; a missing or non-array target is skipped and nothing is created, #764), `merge` (shallow object merge onto an existing object target; a missing, non-object or non-object-valued merge is skipped, #764), `delete` (array index splice or own-property delete), `append_str` (concatenate a string onto an own string field or an existing string array element; any other target is skipped); unknown operations/paths counted as skipped; a `set` or `append` without a `value` is skipped, at the root too, #979), `getCurrentState()` (deep clone), `getLiveState()` (the state itself, read-only, no copy), `reset`, `markComplete`, `getMetadata`. Path grammar (`core/json-path.ts`, internal, shared with `FrameProcessor` and `parseJsonPath`): `$` followed by any number of `.plain`, `[index]` or `["quoted"]` segments. `plain` is non-empty without `.`, `[`, `]`. `index` is `0` or `[1-9][0-9]*` (ASCII, no sign, no leading zeros) up to `Number.MAX_SAFE_INTEGER`; Rust's bound is `usize` (documented divergence; no real array reaches either). `quoted` is the canonical `JSON.stringify` literal of a key that is not plain and has no lone surrogates; non-canonical escapes, plain keys in quotes and a missing `]` are rejected (the Rust grammar of spec 042). `$` alone addresses the root and `$[0]...` indexes an array root. Resolution is strict: only `set` creates missing parents, and only object keys; `append`, `merge`, `append_str` and `delete` need every parent to exist. Every index must already exist (`n < length`, on an array), so an out-of-range, non-array or under-a-missing-key index skips the patch instead of creating sparse arrays or literal keys. The state takes a deep clone of every patch value, so a later patch never changes an earlier frame (#980). `merge` of two plain objects updates the target object in place at any path, at a cost that follows the size of the value (#1019).
A patch counted in `skippedPatches` shall leave the state unchanged (#925).
Code: `json-reconstructor.ts`; test `tests/core/reconstructor-skipped-patch-acceptance.test.ts`.
Status: done.

#### Differences from the Rust applier

The client and `pjson_rs::stream::JsonReconstructor` ([[046-json-reconstruction/spec|046]]) run the shared cases of `crates/pjs-core/tests/fixtures/patch_conformance.jsonl` (#925; `tests/core/patch-conformance-acceptance.test.ts` and `crates/pjs-core/tests/patch_conformance_acceptance.rs`). A case either expects one result of both or names one of the accepted differences below; no other difference is accepted.

| Name | Rust | Client |
|------|------|--------|
| `failing-patch` | the frame aborts; earlier patches stay applied | the patch is skipped and counted; the frame continues |
| `set-creates-parents` | `KeyNotFound` | missing object keys are created |
| `scalar-append` | not a wire patch | pushed once |
| `delete` | not a wire patch | supported |
| `depth-limit` | no limit in `JsonReconstructor` | a patch over `MAX_PATCH_PATH_DEPTH` is skipped |

`depth-limit` has no shared case; `patch-depth-limit.test.ts` covers the client and `reconstructor_has_no_depth_limit` the Rust side.

### FR-010 Prototype-pollution defence
Keys `__proto__`, `constructor` and `prototype` are ordinary data: the reconstructor stores and reads them as own properties for every operation (`set`, `merge`, `append`, `delete`, intermediate and tail). Every read on the walk and at the tail goes through an own-property check, writes use `Object.defineProperty`, intermediates are `Object.create(null)`, and deep clones use null-prototype objects, so no patch can reach a prototype. The former deny-list (`UNSAFE_KEYS`, `assertSafeKey`) was removed (#712).
Code: `json-reconstructor.ts`; test `tests/core/reconstructor-own-keys-acceptance.test.ts`.
Status: done.

### FR-011 Transports
- `HttpTransport` (#735): `startStream` requires `StreamOptions.data` (`ConfigurationError` otherwise) and ignores `endpoint`. `connect()` posts `POST {base}/pjs/sessions {client_info: string}`; a stream runs `POST /pjs/sessions/{sid}/streams {data}`, `POST .../start`, `POST .../generate-frames {priority_threshold, max_frames: 1000}`, then `GET .../frames/stream?priority=<priorityThreshold>` with `Accept: application/x-ndjson` (line-buffered, abortable; the terminal line `{"event":"shutdown"}` is a shutdown marker (FR-013), not a frame; request timeout via `AbortSignal.timeout(config.timeout)`). Skeleton, patches and Complete all come from the server (#829); the client synthesizes none. One stream at a time: a second `startStream` rejects the first with `STREAM_ERROR`; `disconnect()` during a stream rejects it with `ConnectionError`. The page is generated once (not a live tail) and capped at 1002 frames. The frame `GET` uses `cache: 'no-store'`.
- `SSETransport` (#735, #833): same REST sequence as HTTP; frames are read from `.../frames/stream` with `fetch` (`Accept: text/event-stream`) through the HTTP read loop and a bounded line parser (LF or CRLF), so headers and the abort signal apply to every request and no `EventSource` or polyfill is needed. It handles frame data, server `error` and the named `shutdown` event (FR-013). A failed read rejects; there is no reconnection.
- `WebSocketTransport`: connects to `{base with http->ws}/ws` and speaks the shipped `WsMessage` protocol with patch framing. It offers the subprotocol `pjs.v1` and closes and rejects `connect` if the server does not select it; with `webSocketTicket` it also offers `pjs.ticket.<t>` ([[081-websocket-upgrade-auth-subprotocol/spec|081]]). Non-empty config `headers` make `connect`, and non-empty `StreamOptions.headers` make `stream()`, fail with `ConfigurationError` (#827, #835). `startStream` requires `StreamOptions.data` (`JsonValue`, `null` allowed) and `crypto.randomUUID` (`ConfigurationError` otherwise), ignores `endpoint`, and sends `StreamInit {session_id, data, options: {max_frame_size: 65536, framing: 'patch'}}`. The `StreamInit` is serialized first and the active stream is registered only after `socket.send` succeeds, so a `JSON.stringify` or `send` failure (BigInt, cyclic document) rejects `startStream` with that error and leaves no orphaned stream (#763); a serialization failure leaves the previous stream untouched, a `send` failure still supersedes it. `StreamPatch {frame_id, priority, patches: [[op, [segment...], value]]}` maps to a lazily emitted Skeleton frame (payload `{}`, priority 100) followed by Patch frames (those below `priorityThreshold` are dropped, #872) whose paths come from `formatJsonPath`; `StreamComplete` maps to a Complete frame with `total_frames` (the Skeleton, the patch frames and the Complete frame itself, #766) and resolves `startStream`. Receiver limits (#746, #780, spec 067): a `StreamPatch` message whose patch path length plus value depth exceeds `MAX_PATCH_PATH_DEPTH` (128), a single message longer than `maxStreamBytes` (checked before `JSON.parse`; with no active stream the message is dropped), or more than `maxStreamBytes` cumulative UTF-8 bytes of `StreamPatch` messages in one stream, rejects the stream with `ProtocolError` and sends `StreamCancel` before any frame of that message is emitted. A throwing `frame` listener on the Skeleton or a Patch frame sends `StreamCancel` and rejects `startStream` with `StreamError` whose `originalError` is the thrown value (#739); nothing escapes `onmessage`. A throwing listener on the Complete frame is caught in `handleStreamComplete`, the stream still resolves, and the failure is reported through the protected `Transport.reportListenerFailure` (shared with `emitShutdown`, #785). An `Error {session_id, error, code}` for the active session or a null session id rejects with `ProtocolError` (context `{code, error}`); a malformed `StreamPatch` or a `frame_id` gap rejects with `ProtocolError` and sends `StreamCancel`, as does an `Error` reply with a non-numeric `code` or non-string `error` (`Malformed Error reply`); a close before `StreamComplete` rejects with `ConnectionError`. One stream at a time: a second `startStream` sends `StreamCancel` and rejects the first with `StreamError` (`Stream superseded`), `stopStream()` does the same (`Stream stopped`), and `disconnect()` rejects a pending stream and a pending `connect()` with `ConnectionError` (`Client disconnected`). No automatic reconnection; events from a replaced socket are ignored. A document over the server's inbound cap (default 1 MiB per message) makes the server close the socket, so the stream rejects with `ConnectionError` and no code; 413 comes only from plan limits. A null-session `Error` (undecodable message, e.g. 400) carries no id and is attributed to the active stream, so after a superseded `StreamInit` it can fail the stream that replaced it. A document nested past the serde recursion limit gets 400 instead of the 413 `PathTooDeep` that spec 066 describes (#737).
- `Transport` base class: `connect`, `disconnect`, `startStream`, `stopStream`; emits `frame`, `error`, `disconnect`, `shutdown` (`SHUTDOWN_EVENT`).
Code: `transport/*.ts`.
Status: `WebSocketTransport` works against a stock `pjs-core` WebSocket server (#731; server built with `into_make_service_with_connect_info::<SocketAddr>()`; browsers need `AxumWebSocketTransport::with_allowed_origins`). HTTP and SSE work against the shipped REST routes (#735).
Test: `tests/transport/{http,sse}-shipped-routes.test.ts`, `tests/transport/wire-format.test.ts` (HTTP, SSE), `tests/transport/websocket-protocol.test.ts` (fake socket) and `tests/cross-stack/websocket.cross-stack.test.ts` (compiled bundle against `crates/pjs-core/examples/js_client_ws_fixture.rs`).

### FR-014 Stream byte budget on every transport
The internal `StreamByteBudget` (`src/transport/limits.ts`, not exported from `index.ts`) shall cap the cumulative bytes of one stream at `maxStreamBytes` on all three transports: `StreamPatch` message bytes (WebSocket) and response body bytes (HTTP and SSE). The server Skeleton adds about one document size to an HTTP or SSE stream. Once the total exceeds the limit the stream fails with `ProtocolError` (`Stream exceeded maxStreamBytes (<limit>)`) exactly once and the reader is closed. The line reader scans each chunk once, so its buffer is bounded by the budget.
`maxStreamBytes` is validated at construction (`parseMaxStreamBytes` in `validateAndNormalizeConfig` and the `Transport` constructor): a value that is not a positive safe integer throws `ConfigurationError`. A WebSocket message longer than `maxStreamBytes` is rejected before parsing (active stream: `ProtocolError` and `StreamCancel`; none: dropped). Limits not enforced: REST `response.json()` is bounded only by `timeout`.
Status: done (#780, #781, #817). Test: HTTP and SSE cases mirror the WebSocket ones; `tests/transport/sse-error-event.test.ts`.

### FR-015 Experimental transports
`HttpTransport`, `SSETransport` and `WebSocketTransport` carry a TSDoc `@experimental` tag: their surface may change before it is declared stable (#793).
Status: done.

### FR-017 Failed HTTP responses
`HttpTransport` and `SSETransport` shall reject a failed response with a `PJSError` whose message is `HTTP <status>: <statusText>`, followed by ` - <server error>` (control characters replaced by spaces) when the JSON body has an `error` string, is at most 16 KiB and arrives within `min(timeout, 1000)` ms, and whose `context` is `HttpFailureContext { status, serverError?, retryAfter? }` (`retryAfter` is the raw `Retry-After` header; `serverError` is untrusted text). The type is `ValidationError` for 400, 413 and 422, else `ConnectionError` (#1013).
Code: `transport/http.ts::ensureOk`, `readServerError`; test `tests/transport/http-error-responses.test.ts`.
Status: done.

### FR-012 Public exports
`src/index.ts` shall export `PJSClient`, `FrameProcessor`, `JsonReconstructor`, the transports, `WasmBackend`/`createWasmBackend`, `WasmParser`/`createWasmParser`, all types, `createPJSClient`, `validateFrame`, `parseJsonPath`, `VERSION`, `DEFAULT_CONFIG`, `quickStart`.
Status: done.

### FR-013 Server shutdown notification
A stopping server (spec 037 FR-008) ends SSE and NDJSON streams with a marker: SSE `event: shutdown` with data `{"event":"shutdown"}`, NDJSON the terminal line `{"event":"shutdown"}`. `isShutdownMarker(value)` (`transport/base.ts`) accepts exactly an object whose only key is `event` with value `"shutdown"`; any other object (extra keys, other value) is an ordinary frame. A transport shall emit `shutdown` once per stream, never as a frame or an error: `SSETransport` closes the `EventSource` so it cannot auto-reconnect, `HttpTransport` cancels the reader and ignores everything after the marker. `PJSClient` shall emit `PJSEvent.ServerShutdown` (`server_shutdown`) and then `disconnected` with reason `server shutdown`, set the client disconnected, and reject a pending `stream()` that has not settled with `PJSError(PJSErrorType.ServerShutdown)` (`'SERVER_SHUTDOWN'`); an already settled promise is untouched. The client never reconnects on its own.
Code: `transport/base.ts`, `transport/sse.ts`, `transport/http.ts`, `core/client.ts`.
Status: done (#644). Tests: `tests/transport/{sse,http,shutdown-marker,client-shutdown}.test.ts`, `tests/core/client-shutdown-rejection.test.ts`.

### FR-016 Packaging and emitter

`VERSION` shall equal the `package.json` version (injected at build); the published package holds the bundles and one declaration tree for `src`; the UMD bundle is self-contained and defines `PJS`; `PJSClient` and the transports use an own typed emitter (`on`, `once`, `off`, `removeListener`, `removeAllListeners`, `listenerCount`, `emit`), not Node `EventEmitter` (#822, #837, #866).
Status: done.

### Packaging and WASM loading

The CJS, ESM and UMD builds of the packed tarball shall load `WasmBackend` and `createPJSClient` (now defined in `core/client.ts`); the ESM bundle resolves `pjs-wasm` through `createRequire(import.meta.url)` in Node (#879). Transport constructors take the exported type `ResolvedClientConfig`. Coverage uses the `v8` provider (#883). The `exports` map serves `.` as `types` (`dist/index.d.ts`), `import` (`dist/index.mjs`, so Node ESM gets the ESM bundle) and `require` (`dist/index.js`), plus `./package.json`; no other file can be imported (#910). The UMD file stays in the package for `<script>` use.

## Non-Functional Requirements

- NFR-TYPE-001: `tsconfig.json` has `strict`, `noUnusedLocals`, `noUnusedParameters`; `npm run typecheck` is a CI step (`js-client-test`).
- NFR-TEST-001: Jest coverage threshold 80% global (branches/functions/lines/statements) is configured in `jest.config.js` but `npm test` runs without `--coverage`, so it is not enforced in CI.
- NFR-ENV-001: `engines.node` is `^22.20.0 || >=24.5.0` (#812; OpenSSL 3.5+ gives hybrid `X25519MLKEM768` TLS by default; the former `>= 22` of #743 is superseded); CI `js-client-test` runs Node `22.20.0` and `24`. Manual check pending on the first CI run: `node -p process.versions.openssl` on 22.20.0.
- NFR-SEC-001: reconstruction must never mutate `Object.prototype` (FR-010).

## Data Model

`Priority` enum (Critical 100, High 80, Medium 50, Low 25, Background 10); `FrameType` string enum; `Frame = SkeletonFrame | PatchFrame | CompleteFrame` (`frame_type`, `priority`, optional `stream_id`, `sequence`, `timestamp`, `metadata`); `PatchOperation { path: string; value: any; operation }`; `PJSClientConfig`; `PJSEvent` and `PJSEventData`; `StreamStats`, `ProgressInfo`, `PerformanceMetrics`; `PJSError(type, message, context?, originalError?)` with `PJSErrorType` (10 members, including `ServerShutdown`); `StreamOptions`.

## Edge Cases and Errors

| Condition | Result |
|-----------|--------|
| Patch before skeleton (`PJSClient`) | `PJSError(ProtocolError)` |
| Patch path not matching the grammar (no `$`, empty segment, bad index incl. leading zeros, missing `]`) | skipped; rejected by `FrameProcessor.validateFrame` |
| Index past the end, on a non-array, or under a missing key | patch skipped, no sparse array or literal key created |
| Missing parent key | `set` creates the objects; `append`, `merge`, `append_str`, `delete` are skipped and the state is unchanged |
| Root `$` `delete`; root `$` `append` on a non-array root | skipped |
| `delete` of a missing last key | no-op counted as applied; a missing parent or an out-of-range index is skipped |
| `set` or `append` without `value` | rejected by `validateFrame`; skipped by the reconstructor |
| Failed HTTP response | `ValidationError` for 400, 413 and 422, else `ConnectionError`; see FR-017 |
| NDJSON or SSE frame unparsable | `ParseError` emitted, stream rejects with `ConnectionError` |
| WebSocket closes with code != 1000 | up to 5 reconnects |
| No frames within timeout | `TimeoutError` |
| Server shutdown marker (SSE event or NDJSON line) | `server_shutdown` then `disconnected`; pending `stream()` rejects with `ServerShutdown`; no reconnect |

## Success Criteria

1. `npm run typecheck && npm test` pass in `crates/pjs-js-client` (CI `js-client-test`).
2. A mocked transport emitting skeleton, patches and complete yields the final merged object and the documented events (`tests/integration/full-stream.test.ts`).

## Agent Boundaries

- Always: keep `Priority` values and frame/patch field names aligned with the Rust domain (`FramePatch { path, operation, value }`, lowercase operations).
- Ask first: changing endpoint paths or the event names.
- Never: use `any`-typed new public surface where a union exists; touch `Object.prototype`-reachable keys in the reconstructor.

## Open Questions

- Two frame validators (`FrameProcessor.validateFrame` and `utils.validateFrame`) with different rules (priority range, error reporting).
- Endpoint compatibility: the real routes are `POST /pjs/sessions`, `/pjs/sessions/{id}/streams/{stream_id}/frames/stream`, and WebSocket `/ws`; the WebSocket transport speaks the shipped protocol, and HTTP and SSE follow the shipped REST routes (FR-011).
- `ws` is a development dependency and optional peer dependency, but no source file imports it (Rollup lists it as external).
- `createTransport` uses `require()` for the WASM branch inside an ESM-first TypeScript module.
- `PJSClient.stream` timeout uses `||`, so a `0` timeout falls back to the default.
- `PatchApplied` is emitted only for the first patch of a frame.
- `any` is widespread in public types (`Frame.payload`, `PatchOperation.value`, `stream<T = any>`), contrary to the strict-typing rule.

## See Also

[[plan]] | [[074-js-client-wasm-integration/spec]] | [[020-ts-client-wasm-api-sync/spec]] | [[022-ci-js-client-enforcement/spec]] | `crates/pjs-js-client/README.md` | `docs/architecture/SPECIFICATION.md`
