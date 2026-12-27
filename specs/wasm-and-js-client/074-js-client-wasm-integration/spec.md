---
aliases:
  - JS client WASM integration
  - WasmBackend WasmParser wasm-loader
tags:
  - sdd
  - spec
  - typescript
  - wasm
created: 2026-11-15
status: implemented
priority: P2
related:
  - "[[070-wasm-bindings-api/spec]]"
  - "[[072-wasm-packaging-targets/spec]]"
  - "[[073-js-client-core/spec]]"
  - "[[027-wasm-backend-node-init/spec]]"
  - "[[030-wasm-loader-esm-cjs-mismatch/spec]]"
  - "[[020-ts-client-wasm-api-sync/spec]]"
issue: "#383"
code:
  - crates/pjs-js-client/src/utils/wasm-loader.ts
  - crates/pjs-js-client/src/transport/wasm-backend.ts
  - crates/pjs-js-client/src/parser/wasm-parser.ts
  - crates/pjs-js-client/src/core/wasm-frame.ts
  - crates/pjs-js-client/src/types/pjs-wasm.d.ts
  - crates/pjs-js-client/tests/integration/wasm-backend.test.ts
  - crates/pjs-js-client/tests/integration/wasm-parser.test.ts
  - crates/pjs-js-client/tests/integration/wasm-pkg.ts
  - crates/pjs-js-client/tests/parser/wasm-parser.test.ts
verified: 2026-12-07
---

# Spec 074: TypeScript client WASM integration

Part of [[MOC-specs]]; see [[constitution]].

> [!info] Verification (2026-11-15)
> Implemented. Evidence: `wasm-loader.ts`, `wasm-backend.ts`, `wasm-parser.ts`; CHANGELOG entries for #338 (module never assigned) and #383 (Node ESM/CJS loader, CI artifact download, loud CI failure when `pkg` missing). Bug-fix specs [[027-wasm-backend-node-init/spec]] and [[030-wasm-loader-esm-cjs-mismatch/spec]] cover the history.

## Overview

**Problem.** The client should stream and parse locally through `pjs-wasm` in browsers and Node.js, with graceful fallback when the optional package is absent.

**Goal.** Describe the loader, the `WasmBackend` transport, the `WasmParser`, and how they are tested against the real package.

**Out of scope.** The Rust API ([[070-wasm-bindings-api/spec]]); package build ([[072-wasm-packaging-targets/spec]]).

## Functional Requirements

### FR-001 Module loading
`loadWasmModule()` shall: in Node (`process.versions.node`) read `pjs-wasm/package.json` via `require.resolve`, read the `main` glue file, evaluate it as CommonJS (`require` comes from the CJS scope or, in the ESM bundle, `createRequire(import.meta.url)`; `evaluateEsmGlueAsCjs`: strips `export` statements, every `export { ... }` list included (a `--dev` build has two, #1018), rewrites `import.meta.url`, injects `TextEncoder`/`TextDecoder` from `util`, runs under `'use strict'` via `new Function`), read `<main without .js>_bg.wasm` into a cached `Buffer`, and call `init({ module_or_path: buffer })`; in browsers `await import('pjs-wasm')` then `default()`. The in-flight promise is cached so concurrent callers share one instance; a failure clears the cache and rethrows with `cause`.
Code: `wasm-loader.ts`.
Status: done.

### FR-002 Loader failure modes
The loader shall throw explicit errors when no `require` can be obtained, `main` is missing or not a string, or the glue file has no `export { ... }` statement.
Status: done.

### FR-003 WasmBackend transport
`WasmBackend extends Transport` shall: `connect()` load the module and return `sessionId: 'wasm-local'` with features `['wasm','local-streaming','priority-streaming']` (idempotent when connected; failure becomes `PJSError(InitializationError)`); `startStream(endpoint, {jsonData?, data?, minPriority?})` require a connected backend, a document (`jsonData`, else serialized `data`), and no active stream, then build a `PriorityStream`, `setMinPriority(minPriority ?? config.priorityThreshold)`, wire callbacks and call `start(jsonData)`; `stopStream()` and `disconnect()` detach the held stream and `free()` it, or, while `start()` still borrows it, leave freeing to `startStream` after `start()` returns. A stop requested from a listener before completion delivers no further frame and `startStream` rejects with `PJSError(StreamError)` `Stream stopped` (`disconnect`: `ConnectionError` `Client disconnected`), without an `error` event (what a listener throws after the stop, or an `error` listener throws on a rejected input, is the `originalError` of the rejection); a stop from the Complete frame listener leaves `startStream` to resolve (#1023). A finished stream stays held until `stopStream()`.
Code: `wasm-backend.ts`.
Status: done.

### FR-004 Frame conversion
`convertWasmFrame(frameData, source)` (`core/wasm-frame.ts`, shared by `WasmBackend` and `WasmParser`) shall map `FrameData` to the client `Frame`: type via case-insensitive `skeleton|patch|complete` (anything else, including `error`, throws `ValidationError`), `payload` JSON-parsed (failure -> `ParseError`), `sequence` coerced with `Number`, skeleton `complete:false`, patch `payload: { patches: payload.patches || [] }`, `metadata.source` `'wasm'` or `'wasm-parser'`.
Status: done.

### FR-005 Completion
The backend shall end a stream with exactly one `Complete` frame (#1002): it holds back the module's `complete` frame and on `onComplete` emits it with `total_frames` set to the number of frames emitted, itself included; on `onError(msg)` it shall emit one `PJSError(StreamError)` and `startStream` rejects with that same error (#1024). An exception from a frame listener stops delivery and `startStream` rejects with `PJSError(StreamError)` whose `originalError` is that exception, or an `Error` with a non-`Error` value as `cause` (#994).
Status: done.

### FR-006 WasmParser
`WasmParser` shall: `initialize()` (returns `false` and stays native when `preferNative`; on load failure records `initError`, returns `false`); `parse(json)` use `PjsParser.parse` when WASM is available, else `JSON.parse`, wrapping failures in `PJSError(ParseError)` (both paths yield plain objects with `JSON.parse` number semantics, #865); `getImplementation()` return `'wasm'|'native'`; `stream(json, callbacks, minPriority=1)` require WASM (else `InitializationError`), run one `PriorityStream` whose callbacks all fire before the promise settles, and `free()` it only after `start()` has returned (#993). It resolves after a clean run; a rejected input or a throwing callback stops delivery, calls `onError` once and rejects with that `PJSError` (`StreamError`, the thrown value as `originalError`, or as its `cause` when it is not an `Error`); `dispose()` free the parser.
Code: `wasm-parser.ts`; `createWasmParser(options)`.
Status: done.

### FR-007 Fallback declarations
`src/types/pjs-wasm.d.ts` shall declare module `pjs-wasm` (FrameData, StreamStats, PjsParser, PriorityStream, `version`, `init`) for builds where the optional package is absent; the real generated `.d.ts` takes precedence when present. The hand-written subset must be kept in sync manually; `typecheck:wasm-drift` checks against the real bindings.
Status: done.

### FR-008 Test guard
Integration suites shall use `describeWasmPkg` (`tests/integration/wasm-pkg.ts`): when `crates/pjs-wasm/pkg` (or `../pjs-wasm/pkg`) exists run normally; otherwise `describe.skip` locally, and under `process.env.CI` register a failing test that explains how to build the package.
Status: done.

## Non-Functional Requirements

- NFR-COMPAT-001: loader must work in Jest (jsdom, no `--experimental-vm-modules`) and plain Node 22+.
- NFR-REL-001: a missing `pkg` in CI must fail, not skip (#383).
- NFR-CI-001: `js-client-test` depends on the `wasm-build-web` artifact (see [[078-ci-pipeline/spec]]).

## Data Model

`WasmStreamOptions extends StreamOptions { jsonData?: string; minPriority?: number }`; `WasmParserOptions { debug?, preferNative? }`; `StreamingCallbacks { onFrame?, onComplete?, onError? }`.

## Edge Cases and Errors

| Condition | Error type |
|-----------|-----------|
| `startStream` before `connect` | `ConnectionError` |
| no `jsonData` and no `data` | `ValidationError` |
| second `startStream` while one is active | `StreamError` |
| `stopStream()` / `disconnect()` from a listener during delivery | `StreamError` `Stream stopped` / `ConnectionError` `Client disconnected` |
| unknown frame type from WASM | `ValidationError` |
| payload not JSON | `ParseError` |
| WASM missing for `WasmParser.stream` | `InitializationError` |

## Success Criteria

1. `npm test` in `crates/pjs-js-client` with `crates/pjs-wasm/pkg` built runs `wasm-backend.test.ts` (6 describe groups: Initialization, Streaming, Error Handling, Memory Management, Frame Conversion, Debug Mode) and `wasm-parser.test.ts` against the real module.
2. The mocked-module suite `tests/parser/wasm-parser.test.ts` passes without the package.

## Agent Boundaries

- Always: change `pjs-wasm.d.ts` together with the Rust JS API; keep `{ module_or_path }` init form.
- Ask first: moving the Node loader to native ESM.
- Never: call `free()` on a stream from inside one of its own callbacks; `start()` still borrows it (#993).

## Open Questions

- `PJSClient.stream()` works over WASM, also repeatedly: it releases the previous finished stream and yields one microtask before a new stream registers its handlers, so a call from a frame callback does not free the running stream.
- `currentStream` is cleared only by `stopStream`/`disconnect`; after a normal completion the next `startStream` fails with "A stream is already active" until `stopStream()` is called.
- `mapFrameType` has no `error` case although Rust `FrameData.type` can be `"error"`.
- `WasmParser.parser: any` and `Frame.payload: any` weaken typing.
- Node loader evaluates the glue with `new Function`; it trusts the installed `pjs-wasm` package.

## See Also

[[plan]] | [[070-wasm-bindings-api/spec]] | [[073-js-client-core/spec]] | [[027-wasm-backend-node-init/spec]] | [[030-wasm-loader-esm-cjs-mismatch/spec]] | `crates/pjs-js-client/examples/wasm-backend-demo.ts`
