# PJS JavaScript/TypeScript Client

[![npm version](https://img.shields.io/npm/v/@pjson/node)](https://www.npmjs.com/package/@pjson/node)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/bug-ops/pjs#license)
[![TypeScript](https://img.shields.io/badge/TypeScript-Ready-blue.svg)](https://www.typescriptlang.org/)

**Progressive JSON Loading for JavaScript & TypeScript Applications**

The official JavaScript/TypeScript client library for the Priority JSON Streaming Protocol (PJS). Deliver JSON data progressively with intelligent prioritization for optimal user experience and performance.

## ✨ Features

- 🚀 **Progressive Loading**: Render critical data first, details later
- ⚡ **Priority-Based Streaming**: Critical fields arrive in milliseconds
- 🎯 **Smart Reconstruction**: Automatic JSON patching and assembly
- 🌐 **Multiple Transports**: WebSocket, plus HTTP and Server-Sent Events (see [Transport Options](#-transport-options))
- 🛡️ **Type Safety**: Full TypeScript support with comprehensive types
- 📊 **Performance Metrics**: Built-in monitoring and statistics
- 🎨 **React Integration**: (Coming soon) Hooks and components
- 📱 **Framework Agnostic**: Works with any JavaScript framework

## 🏃‍♂️ Quick Start

### Installation

```bash
npm install @pjson/node
# or
yarn add @pjson/node
# or
pnpm add @pjson/node
```

In a browser without a bundler, load the UMD build. It has no module dependencies and defines the global `PJS`:

```html
<script src="https://unpkg.com/@pjson/node/dist/index.umd.js"></script>
<script>
  const client = new PJS.PJSClient({ baseUrl: 'http://localhost:3000' });
  client.stream('/', { data: { id: 1, name: 'Ada' } }).then((result) => console.log(result));
</script>
```

### Basic Usage

You give the client a document, the server sends it back most important values first, and you render as it arrives. The HTTP, SSE and WebSocket transports require `StreamOptions.data` and ignore the `endpoint` argument, so these examples pass `'/'`.

```typescript
import { PJSClient, Priority } from '@pjson/node';

const client = new PJSClient({ baseUrl: 'http://localhost:3000' });

const result = await client.stream('/', {
  data: { id: 1, name: 'Ada', logs: ['signed in'] },
  onRender: (partialData, metadata) => {
    if (metadata.priority >= Priority.High) {
      console.log('Important data so far:', partialData);
    }
  },
  onProgress: (progress) => {
    console.log(`Frames received: ${progress.framesReceived}`);
  }
});

console.log('Complete data:', result);
await client.disconnect();
```

### Quick Start Helper

```typescript
import { quickStart } from '@pjson/node';

const client = await quickStart('http://localhost:3000');
const profile = await client.stream('/', { data: { id: 1, name: 'Ada' } });
await client.disconnect();
```

## 📚 API Reference

### PJSClient

Main client class for streaming JSON data.

```typescript
class PJSClient {
  constructor(config: PJSClientConfig)
  
  async connect(): Promise<string>
  async disconnect(): Promise<void>
  async stream<T>(endpoint: string, options?: StreamOptions): Promise<T>
  
  getSessionId(): string | undefined
  getStreamStats(): StreamStats[]
  isClientConnected(): boolean
  
  // Event listeners
  on(event: PJSEvent, listener: EventListener): this
}
```

#### Configuration

```typescript
interface PJSClientConfig {
  baseUrl: string                    // PJS server URL
  transport?: TransportType          // 'http' (default) | 'websocket' | 'sse' | 'wasm'
  sessionId?: string                 // Existing session ID
  headers?: Record<string, string>   // HTTP and SSE only
  webSocketTicket?: () => Promise<string> // WebSocket authentication
  timeout?: number                   // Request timeout (default: 30000)
  debug?: boolean                    // Enable debug logging
  priorityThreshold?: Priority       // Minimum priority to receive (default: Background)
  maxStreamBytes?: number            // Max bytes per stream, see Receive limits (default: 16 MiB)
  stateDelivery?: 'live' | 'snapshot' // Per-frame state: 'live' (default, read-only, no copy) or a clone
}
```

#### Stream Options

```typescript
interface StreamOptions {
  onRender?: RenderCallback           // Progressive rendering
  onProgress?: ProgressCallback       // Progress updates
  timeout?: number                    // Stream timeout
  data?: JsonValue                    // Document to stream (required by HTTP, SSE and WebSocket)
  queryParams?: Record<string, string>
  headers?: Record<string, string>    // HTTP and SSE only
}
```

### Priority System

```typescript
enum Priority {
  Critical = 100,    // User identity, errors, status
  High = 80,         // Names, titles, key information
  Medium = 50,       // Descriptions, content
  Low = 25,          // Metadata, timestamps
  Background = 10    // Analytics, large datasets
}
```

These are the common levels. Frames may carry any integer protocol priority from 1 to 255.

### Event System

```typescript
import { PJSEvent } from '@pjson/node';

// Listen for events
client.on(PJSEvent.SkeletonReady, ({ data, processingTime }) => {
  console.log('Initial structure ready:', data);
});

client.on(PJSEvent.PatchApplied, ({ patch, priority, path, appliedPatches, skippedPatches }) => {
  console.log(`Applied ${patch.operation} to ${path} (${appliedPatches} applied, ${skippedPatches} skipped)`);
});

client.on(PJSEvent.StreamComplete, ({ data, stats, totalTime }) => {
  console.log(`Stream completed in ${totalTime}ms`);
  console.log('Final data:', data);
  console.log('Statistics:', stats);
});

client.on(PJSEvent.ProgressUpdate, (progress) => {
  console.log(`Frames received: ${progress.framesReceived}`);
});

client.on(PJSEvent.ServerShutdown, () => {
  console.log('Server is shutting down; reconnect later');
});
```

A stopping server ends a stream with a shutdown marker: the named SSE event
`shutdown` (data `{"event":"shutdown"}`) or, for HTTP, the terminal NDJSON line
`{"event":"shutdown"}`. The client emits `server_shutdown`, then `disconnected`
with reason `server shutdown`, never reconnects on its own, and rejects a
pending `stream()` that has not completed with a `PJSError` of type
`SERVER_SHUTDOWN`.

## 🌐 Transport Options

**Note:** The HTTP, SSE and WebSocket transports are experimental: their wire format is documented below and may still change before `1.0`.

The WebSocket transport works against a stock `pjs-core` WebSocket server (see
[WebSocket Transport](#websocket-transport)).

The HTTP and SSE transports work against any stock `create_pjs_router*` server.
Per `client.stream(endpoint, { data })` (`data` is required, `endpoint` is
ignored) they call the shipped REST routes:

1. `POST /pjs/sessions` with `{"client_info": "<string>"}` on `connect()`.
2. `POST /pjs/sessions/{sid}/streams` with `{data}`, then `POST .../start`, then
   `POST .../generate-frames` with `{priority_threshold, max_frames: 1000}`,
   which completes the server stream.
3. `GET .../frames/stream?priority=<priorityThreshold>`, read with `fetch`:
   NDJSON for HTTP (`Accept: application/x-ndjson`), `text/event-stream` for SSE.
4. `POST /pjs/sessions/{sid}/close` on `disconnect()`. A stream that is aborted
   or fails before its frames exist is cancelled with
   `POST .../streams/{stid}/cancel`. Both calls are best effort.

The server sends a Skeleton frame, Patch frames and a Complete frame.
`stream()` resolves only after the Complete frame and every announced frame
have arrived; a missing or unparsable frame rejects it with a
`ConnectionError`.

On HTTP and SSE, values below `priorityThreshold` are withheld: they are absent from the result,
not replaced by a placeholder. An object with nothing left inside is absent
too, and an array is sent whole or not at all. A withheld root object resolves
as `{}`, a withheld root array or scalar as `null`.

The WASM transport applies `priorityThreshold` too, as the minimum priority of
the local module. A frame listener that throws stops delivery and rejects the
stream. `WasmParser.stream()` rejects the same way when a callback throws, with
the exception as `originalError`. A thrown value that is not an `Error` is the
`cause` of `originalError`. A frame listener may call `disconnect()` (or, on a
`WasmBackend`, `stopStream()`): delivery stops and the pending call rejects with
`Client disconnected` (or `Stream stopped`).

Limits: one stream at a time (a second `stream()` rejects the first with
`STREAM_ERROR`); the frames are generated once, not a live tail; at most 1000
patch frames per stream; no automatic reconnection.

### HTTP Transport (Default)

Best for: Simple integration, maximum compatibility

```typescript
import { PJSClient, TransportType } from '@pjson/node';

const client = new PJSClient({
  baseUrl: 'http://localhost:3000',
  transport: TransportType.HTTP
});
```

### WebSocket Transport

Best for: Real-time applications, bi-directional communication

The client uploads the document and the server streams it back by priority, so
`StreamOptions.data` is required (`null` is a valid document):

```typescript
import { PJSClient, TransportType } from '@pjson/node';

const client = new PJSClient({
  baseUrl: 'ws://localhost:3000',
  transport: TransportType.WebSocket
});

const document = await client.stream('/ignored', { data: { id: 1, name: 'Ada' } });
```

How it behaves:

- It connects to `{baseUrl}/ws` (`http`/`https` map to `ws`/`wss`) and speaks the
  `pjs-core` `WsMessage` protocol with patch framing. The `endpoint` argument is
  ignored.
- One stream at a time: starting a second stream cancels the first, and the
  first `stream()` rejects with `STREAM_ERROR` (as does `stopStream()`).
  `disconnect()` rejects a pending stream with a `ConnectionError`. There is no
  automatic reconnection; a socket that closes mid-stream rejects with a
  `ConnectionError`.
- A server `Error` reply rejects with a `ProtocolError` whose `context` is
  `{ code, error }`. A document over the server's inbound cap (1 MiB by
  default) makes the server close the socket, so the stream rejects with a
  `ConnectionError` and no code; 413 comes only from plan limits. A document
  nested deeper than the server's JSON recursion limit is answered with 400,
  not the 413 `PathTooDeep` that spec 066 describes (#737).
- The server's 400 for an undecodable message carries no session id, so it is
  attributed to the active stream; after a superseded `StreamInit` it can fail
  the stream that replaced it.
- The reconstructed object has the server's **sorted** key order, not the input
  order.
- It needs `globalThis.WebSocket` (browsers and supported Node versions have it;
  elsewhere assign one from `ws`, an optional peer dependency, `^8.23.0`) and `globalThis.crypto.randomUUID`; without
  `randomUUID`, `stream()` rejects with a `ConfigurationError`.
- `data` is typed `JsonValue`. A document declared as an `interface` is not
  assignable to it (interfaces lack an index signature); declare it with a
  `type` alias or annotate it once:

  ```typescript
  const payload: JsonValue = { id: 1, tags: ['a'] };
  ```

**Authentication.** The browser WebSocket API cannot send headers, so a non-empty
`headers` in the client config (on `connect()`) or in `StreamOptions` (on
`stream()`) throws a `ConfigurationError`. Supply a single-use ticket instead:

```typescript
import { PJSClient, TransportType } from '@pjson/node';

declare const apiKey: string; // your application's credential

const client = new PJSClient({
  baseUrl: 'wss://api.example.com',
  transport: TransportType.WebSocket,
  webSocketTicket: async () => {
    const response = await fetch('https://api.example.com/pjs/ws/tickets', {
      method: 'POST',
      headers: { 'X-PJS-API-Key': apiKey }
    });
    if (!response.ok) throw new Error(`Ticket request failed: ${response.status}`);
    const { ticket } = (await response.json()) as { ticket: string };
    return ticket;
  }
});
```

The callback runs once per `connect()`. If it rejects, or returns something other
than 1 to 512 characters of `[A-Za-z0-9_-]`, the connect fails.

Server requirements (Rust side):

- The server must select the `pjs.v1` subprotocol, as a `pjs-core` server does.
- For tickets, mount `create_ws_ticket_router` behind authentication and rate
  limiting, and put `WsTicketLayer` on the upgrade route. Use
  `WsTicketLayer::with_header_auth` if native clients that send headers share the
  route. See
  [WebSocket Authentication](https://github.com/bug-ops/pjs/blob/main/SECURITY.md#websocket-authentication).

- Serve the router with `into_make_service_with_connect_info::<SocketAddr>()`;
  without connect info every upgrade is answered with 500.
- Browsers always send an `Origin` header, and the default origin policy rejects
  any upgrade that carries one with 403. Build the server with
  `AxumWebSocketTransport::new().with_allowed_origins(vec![...])` to accept
  browser clients. Node's `ws` sends no `Origin` by default, so it connects to
  a stock server.

**Breaking changes (WebSocket):**

- The server must select the `pjs.v1` subprotocol.
- Non-empty `headers` throw a `ConfigurationError` instead of being ignored.
- The old `start_stream`/`stop_stream` protocol and the `/pjs/ws` path are gone;
  the transport talks to `/ws`.
- `StreamOptions.data` is required for the WebSocket transport.
- Automatic reconnection was removed.
- `connect()` now advertises the feature `patch-framing` instead of
  `realtime`/`multiplexing`.
- `PatchOperation.operation` gains `append_str`, so exhaustive switches over the
  operation need a new case; `PATCH_OPERATIONS` lists all operations.
- A root-path `append` now pushes onto an array root instead of being skipped.
- A patch whose path length plus value depth exceeds `MAX_PATCH_PATH_DEPTH`
  (128), or more than `maxStreamBytes` of `StreamPatch` messages in one stream,
  drops the stream with a `ProtocolError`. A message longer than
  `maxStreamBytes` is rejected before it is parsed.
- A throwing `frame` listener now fails the stream with a `StreamError`
  instead of leaving it pending until the timeout.
- `Complete.total_frames` counts the skeleton, the patch frames and the Complete
  frame, so `framesReceived === totalFrames` at completion.

**Breaking changes (client):**

- `Priority.High` is `80` instead of `75`, matching Rust and WASM. Replace literal `75` thresholds with `Priority.High`.
- `ProgressInfo.bytesReceived` is removed (it was always `0`).
- `append` and `merge` patches need an existing array or object at the target;
  otherwise they are skipped and the state is unchanged (previously the target
  was created or replaced, including a root `merge`).
- A skipped patch now changes nothing: only `set` creates missing parent
  objects. A `delete` below a missing parent is skipped (previously it was
  counted as applied and created the parent).
- `onRender` and the `skeleton_ready`/`patch_applied` events receive the
  reconstructor's live state (typed `DeepReadonly`) by default; set
  `stateDelivery: 'snapshot'` for an independent copy per frame.
- `engines.node` is `^22.20.0 || >=24.5.0` (see Requirements below).
- An invalid `maxStreamBytes` throws a `ConfigurationError`.
- Options that had no effect are removed from the configuration and stream
  options. `priorityThreshold` now also applies to the WebSocket and WASM transports.
- `PJSClient` no longer extends Node's `EventEmitter`. It provides `on`, `off`,
  `once`, `emit`, `removeListener`, `removeAllListeners` and `listenerCount`.
- HTTP and SSE require a server that sends Skeleton and Complete frames.
- The package has an `exports` map: deep imports such as
  `@pjson/node/dist/index.js` no longer resolve, and the ESM bundle is
  `dist/index.mjs` (was `dist/index.esm.js`). Import from `@pjson/node`.
- Node ESM `import` loads the ESM bundle, which has no default export: use
  named imports.
- `require` and `import` load separate copies of the package. `instanceof
  PJSError` works across them; `instanceof` with other classes does not.
- A frame priority outside 1 to 255, and a `set` or `append` patch without a
  value, are rejected.
- The WASM transport emits one `Complete` frame.
- Failed HTTP responses carry the server error and `Retry-After`; 400, 413 and
  422 are a `ValidationError` (see [Error Handling](#error-handling)).

### Server-Sent Events

Best for: servers or proxies that handle `text/event-stream` better than NDJSON

```typescript
import { PJSClient, TransportType } from '@pjson/node';

const client = new PJSClient({
  baseUrl: 'http://localhost:3000',
  transport: TransportType.ServerSentEvents,
  headers: { Authorization: 'Bearer <token>' }
});
```

The SSE transport reads the event stream with `fetch`, not `EventSource`. It
runs on Node.js without a polyfill, and `headers` apply to every request,
including the event stream, so it works with authenticated servers. It does not
reconnect on its own.

**Receive limits (all transports):**

- `maxStreamBytes` must be a positive safe integer; anything else throws a
  `ConfigurationError` when the client is created.
- It caps the `StreamPatch` messages of one stream (WebSocket) or the frame
  response body (HTTP and SSE); exceeding it ends the stream with a
  `ProtocolError`.
- On HTTP and SSE the Skeleton frame repeats the document's structure, which
  adds up to about one document size to the body. Leave that headroom.
- Patch nesting is bounded at 128 levels: the path length plus the depth of the
  value. Deeper patches are rejected (WebSocket), skipped (reconstructor) or
  reported as `success: false` (skeleton).

**Limits the client cannot enforce:**

- The REST calls before the frame read use `response.json()`, which is bounded
  only by `timeout`, not by `maxStreamBytes`. This includes the
  `generate-frames` response, which carries the generated frames.

## 🎨 Advanced Examples

### React Integration

```typescript
import React, { useState, useEffect } from 'react';
import { PJSClient, Priority } from '@pjson/node';

function UserProfile({ userId }: { userId: string }) {
  const [userData, setUserData] = useState(null);
  const [loading, setLoading] = useState(true);
  
  useEffect(() => {
    const client = new PJSClient({
      baseUrl: process.env.REACT_APP_API_URL,
      stateDelivery: 'snapshot' // a new object per frame, so React re-renders
    });
    
    client.stream('/', {
      data: { id: userId, name: 'Ada', email: 'ada@example.com' },
      onRender: (partialData, metadata) => {
        // Update UI progressively
        setUserData(partialData);
        
        // Stop loading spinner when critical data arrives
        if (metadata.priority >= Priority.High) {
          setLoading(false);
        }
      }
    });

    return () => void client.disconnect();
  }, [userId]);
  
  if (loading) return <div>Loading...</div>;
  
  return (
    <div>
      <h1>{userData?.name || 'Loading name...'}</h1>
      <p>{userData?.email || 'Loading email...'}</p>
      {/* More fields will populate progressively */}
    </div>
  );
}
```

### Priority Threshold

Ask only for what you need right now:

```typescript
const client = new PJSClient({
  baseUrl: 'http://localhost:3000',
  priorityThreshold: Priority.Critical
});

const summary = await client.stream('/', {
  data: { id: 7, status: 'active', logs: ['signed in'] }
});
console.log(summary); // { id: 7, status: 'active' }
```

The server assigns the priorities from field names and value shapes.

### Performance Monitoring

```typescript
await client.stream('/', { data: { id: 1 } });

for (const { totalFrames, performance } of client.getStreamStats()) {
  console.log(`Frames: ${totalFrames}`);
  console.log(`Time to skeleton: ${performance.timeToSkeleton}ms`);
  console.log(`Total time: ${performance.timeToCompletion}ms`);
}
```

`getStreamStats()` covers the running streams and the last 100 finished ones. `disconnect()` clears them.

### Error Handling

```typescript
import { PJSError, PJSErrorType } from '@pjson/node';

try {
  await client.stream('/', { data: { id: 1 } });
} catch (error) {
  if (error instanceof PJSError) {
    switch (error.type) {
      case PJSErrorType.ConnectionError:
        console.error('Connection failed:', error.message);
        break;
      case PJSErrorType.TimeoutError:
        console.error('Stream timed out:', error.message);
        break;
      case PJSErrorType.ParseError:
        console.error('Invalid data received:', error.message);
        break;
      case PJSErrorType.ValidationError:
        console.error('Refused:', error.message);
        break;
    }
  }
}
```

A failed HTTP response (HTTP and SSE transports) throws with the status and the
server's error text in the message and an `HttpFailureContext`
(`{ status, serverError?, retryAfter? }`) in `error.context`. Statuses 400, 413
and 422 are a `ValidationError`: sending the same input again will not succeed.
Any other status is a `ConnectionError`; a 503 usually carries `retryAfter`.
The client waits at most 1 s for the error body and then reports the status
alone. `serverError` is text from the server: treat it as untrusted and escape
it before rendering or logging. In `error.message` its control characters are
replaced by spaces.

## 🔧 Utilities

### Frame Validation

```typescript
import { validateFrame } from '@pjson/node';

const isValidFrame = validateFrame(receivedData);
```

### JSON Path Parsing

```typescript
import { parseJsonPath } from '@pjson/node';

const result = parseJsonPath('$.user.profile[0].name');
console.log(result.segments); // ['user', 'profile[0]', 'name']
console.log(result.isValid);  // true
```

A path is `$` followed by `.key`, `["quoted key"]` or `[n]` segments (`$`, `$[0].a`, `$.m[0][1]`, `$.user-id`, `$["a.b"]`); unquoted keys are non-empty and contain no `.`, `[` or `]`, and indices are canonical non-negative safe integers (no signs or leading zeros).

## 🚀 Performance Benefits

### Traditional JSON Loading
```
Time →  |-------- 2000ms --------| 
Data →  [                    ████] ← All data at once
UI   →  [          loading...    ] ← User waits
```

### PJS Progressive Loading
```
Time →  |-------- 2000ms --------| 
Data →  [██]    [██]    [██]   [█] ← Progressive chunks
UI   →  [█]     [██]    [███] [██] ← Immediate rendering
        ↑        ↑       ↑     ↑
      50ms     200ms    500ms  2000ms
   Critical    High    Medium   Low
```

The timings above are illustrative, not measurements: actual gains depend on the document, the priorities and the network.

## 🛠️ Development

### Building

```bash
npm install
npm run build
```

### Verify (matches CI)

```bash
npm ci && npm run typecheck && npm run lint && npm test
```

Run `npm ci` first: a stale `node_modules` fails lint (for example `Cannot find package '@eslint/js'`) while CI, which installs from the lockfile, passes.

### Testing

```bash
npm test
npm run test:watch
npm run test:coverage
```

### Linting

```bash
npm run lint
npm run lint:fix
```

## 🤝 Contributing

We welcome contributions! Please see our [Contributing Guide](https://github.com/bug-ops/pjs/blob/main/CONTRIBUTING.md) for details.

### Development Setup

```bash
git clone https://github.com/bug-ops/pjs
cd pjs/crates/pjs-js-client
npm install
npm run dev
```

## 📋 Requirements

- **Node.js**: `^22.20.0 || >=24.5.0`. These releases bundle OpenSSL 3.5, which
  negotiates the hybrid post-quantum key exchange `X25519MLKEM768` in TLS by
  default; older Node versions fall back to classical key exchange.
- **TypeScript**: 5.0+ (for TypeScript projects)
- **Modern Browser**: ES2020 support required

## 📄 License

Licensed under either of:
- **Apache License, Version 2.0** ([LICENSE-APACHE](https://github.com/bug-ops/pjs/blob/main/LICENSE-APACHE))
- **MIT License** ([LICENSE-MIT](https://github.com/bug-ops/pjs/blob/main/LICENSE-MIT))

at your option.

## 🔗 Related Projects

- **[pjson-rs](https://github.com/bug-ops/pjs/tree/main/crates/pjs-core)** - Rust implementation and core protocol
- **[PJS Server Examples](https://github.com/bug-ops/pjs/tree/main/crates/pjs-core/examples)** - Server implementations
- **[PJS Benchmarks](https://github.com/bug-ops/pjs/tree/main/crates/pjs-bench)** - Performance comparisons

---

<div align="center">

**[Documentation](https://docs.rs/pjson-rs) • [Examples](https://github.com/bug-ops/pjs/tree/main/crates/pjs-core/examples) • [Benchmarks](https://github.com/bug-ops/pjs/tree/main/crates/pjs-bench) • [GitHub](https://github.com/bug-ops/pjs)**

Made with ❤️ for the JavaScript community

</div>