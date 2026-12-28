# Priority JSON Streaming Protocol (PJS)

Version: 0.11 (describes `pjson-rs` 0.11.0 as shipped)  
Status: Informative architecture document; the code and the per-capability documents under `specs/` are authoritative

## Implementation Status

Sections 3 to 8 and 11 describe the protocol as `pjson-rs` 0.11 ships it. The original draft design (`@type` envelopes, JSON Pointer paths, `op: replace`) was never implemented and is no longer described here; it survives in the git history of this file. Sections 1, 2, 9 and 10 are design background. Where this document and the code differ, the code and the documents under `specs/` win (WebSocket: `specs/websocket/067-websocket-wire-protocol/spec.md`; HTTP streaming: `specs/http/063-http-streaming-negotiation/spec.md`).

Shipped behavior at a glance:

| Topic | Shipped in 0.11 |
|-------|----------------|
| Priority range | 1-255; zero is rejected by the `Priority` type. Named levels: `CRITICAL` 100, `HIGH` 80, `MEDIUM` 50, `LOW` 25, `BACKGROUND` 10 |
| HTTP generation | `generate-frames` produces a `Skeleton`, `Patch` frames and a `Complete`, and completes the stream (section 6.4) |
| Frame types | `Skeleton`, `Patch`, `Complete`, `Error` (typed `FrameBody`); keep-alive on WebSocket is `Ping`/`Pong` |
| WebSocket envelope | `{"type": "<Variant>", "data": {...}}` (`WsMessage`), one JSON document per text frame |
| HTTP envelope | One frame JSON object per NDJSON line or per SSE `data:` event |
| Patch operations | WebSocket `WirePatch` arrays `[op, path, arg]` with `set`, `merge`, `append`, `append_str`; HTTP patch frames carry `set` only |
| Path addressing | Domain `JsonPath`: text `$.key[0]` or `$["a.b"]`; on the WebSocket wire an array of segments (string = key, integer = index), at most 128 segments |
| Content negotiation | `GET /pjs/sessions/{sid}/streams/{stid}/frames/stream` selects SSE or NDJSON from `Accept`; no 406 |
| Not implemented | A dedicated `application/pjs+json` media type and `PJS-*` headers, relative paths, array chunk metadata, `move`/`copy`/`remove` patch operations |

## Abstract

Priority JSON Streaming Protocol (PJS) is a protocol for efficient, prioritized transmission of JSON documents over network streams. It enables clients to receive and process critical data immediately while less important data continues streaming in the background.

## 1. Introduction

### 1.1 Motivation

Traditional JSON APIs require complete document transmission before parsing can begin, leading to:

- High latency for time-to-first-byte (TTFB)
- Poor user experience with large payloads
- Inefficient bandwidth usage for partial data needs
- Memory overhead for large documents

PJS solves these problems by:

- Transmitting data in priority order
- Enabling incremental parsing and rendering
- Reducing perceived latency by 5-10x
- Supporting partial document transmission

### 1.2 Design Principles

1. **Progressive Enhancement** - Works with standard JSON, enhances when both sides support PJS
2. **Typed Addressing** - Paths are structured segments (`JsonPath`), so any object key is expressible without escaping
3. **Transport Agnostic** - Works over HTTP/1.1, HTTP/2, WebSocket, or raw TCP
4. **Backwards Compatible** - Falls back to regular JSON for non-PJS clients

### 1.3 Terminology

- **Skeleton** - Initial JSON structure with empty/default values
- **Patch** - Update to specific paths in the skeleton
- **Frame** - Single transmission unit in the protocol
- **Priority** - Numeric value from 1 to 255 indicating transmission order; higher is sent first
- **JsonPath** - Typed path to a value in a JSON document: a sequence of object keys and array indexes

## 2. Protocol Overview

### 2.1 Transmission Flow

```plain
Client                          Server
  |                                |
  |--------- Request ------------->|
  |     (Accept or StreamInit)     |
  |                                |
  |<-------- Skeleton -------------|
  |        (structure only)        |
  |                                |
  |<-------- Patch P100 -----------|
  |       (critical data)          |
  |                                |
  |<-------- Patch P90 ------------|
  |        (important data)        |
  |                                |
  |<-------- Patch P50 ------------|
  |        (normal data)           |
  |                                |
  |<-------- Patch P10 ------------|
  |         (low priority)         |
  |                                |
  |<-------- Complete -------------|
  |         (end signal)           |
  |                                |
```

### 2.2 Content Negotiation

HTTP clients choose the framing with the standard `Accept` header; PJS defines no custom media type or headers:

```http
GET /pjs/sessions/{session_id}/streams/{stream_id}/frames/stream HTTP/1.1
Accept: text/event-stream
```

| `Accept` prefers | Response `Content-Type` |
|------------------|-------------------------|
| `text/event-stream` | `text/event-stream` |
| `application/x-ndjson` | `application/x-ndjson` |
| anything else, or no header | `application/x-ndjson` |

The route never answers 406. WebSocket clients negotiate the `pjs.v1` subprotocol during the upgrade and send their stream options in `StreamInit` (section 6.3).

## 3. Frame Format

A frame is one transmission unit. The same four frame kinds appear on every transport; the envelope around them depends on the transport (section 3.7).

### 3.1 Frame Structure

A frame encodes as a JSON object with these fields, shown here as returned by the HTTP frame endpoints:

```json
{
  "stream_id": "0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11",
  "frame_type": "Skeleton",
  "priority": 100,
  "sequence": 1,
  "timestamp": "2026-11-18T10:15:30.123456Z",
  "payload": {},
  "metadata": {}
}
```

| Field | Type | Meaning |
|-------|------|---------|
| `stream_id` | UUID string | Stream the frame belongs to |
| `frame_type` | `"Skeleton"`, `"Patch"`, `"Complete"` or `"Error"` | Selects the shape of `payload` |
| `priority` | integer 1-255 | Transmission priority; higher is more important |
| `sequence` | integer | Position of the frame within the stream |
| `timestamp` | RFC 3339 string | Creation time |
| `payload` | object | Frame-specific content (sections 3.2 to 3.5) |
| `metadata` | object of strings | Free-form string attributes; empty by default |

Decoding validates the frame: the payload must match `frame_type`, and `Skeleton`, `Complete` and `Error` frames must carry a critical priority (100 or above).

### 3.2 Skeleton Frame

The initial document structure. The `payload` is the skeleton document itself. Over HTTP it holds only the values the patches deliver (section 6.4):

```json
{
  "stream_id": "0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11",
  "frame_type": "Skeleton",
  "priority": 100,
  "sequence": 1,
  "timestamp": "2026-11-18T10:15:30.123456Z",
  "payload": {"user": {"id": 0, "name": null}},
  "metadata": {}
}
```

### 3.3 Patch Frame

Updates paths in the document. The `payload` holds a non-empty `patches` array; each entry sets a value at a text path:

```json
{
  "stream_id": "0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11",
  "frame_type": "Patch",
  "priority": 80,
  "sequence": 2,
  "timestamp": "2026-11-18T10:15:30.125000Z",
  "payload": {
    "patches": [
      {"path": "$.user.id", "operation": "set", "value": 12345},
      {"path": "$.user.name", "operation": "set", "value": "Alice Johnson"}
    ]
  },
  "metadata": {}
}
```

The only operation in an HTTP patch frame is `set`: it replaces the value at `path`. The WebSocket carries a richer set (section 3.6).

### 3.4 Complete Frame

Signals successful stream completion. `payload` is `{}` or carries an optional `checksum` string:

```json
{
  "stream_id": "0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11",
  "frame_type": "Complete",
  "priority": 100,
  "sequence": 3,
  "timestamp": "2026-11-18T10:15:30.200000Z",
  "payload": {},
  "metadata": {}
}
```

### 3.5 Error Frame

Communicates an error during streaming. `payload` carries a `message` and an optional machine-readable `code`:

```json
{
  "stream_id": "0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11",
  "frame_type": "Error",
  "priority": 100,
  "sequence": 4,
  "timestamp": "2026-11-18T10:15:30.210000Z",
  "payload": {"message": "stream failed", "code": "INTERNAL"},
  "metadata": {}
}
```

### 3.6 Patch Operations

The WebSocket carries patches as `WirePatch` arrays `[op, path, arg]`:

| `op` | `arg` | Effect at `path` |
|------|-------|------------------|
| `set` | any JSON value | Replaces the value; path `[]` replaces the whole document; a missing key in a parent object is inserted; a parent array needs an existing index |
| `merge` | object | Shallow insert or replace of each entry into the object at `path` |
| `append` | array | Appends the elements to the array at `path` |
| `append_str` | string | Appends the string to the string at `path` |

```json
["merge", [], {"a": 1}]
["append", ["items"], [1, 2]]
["set", ["users", 0, "name"], "x"]
```

Wrong arity, an unknown `op`, a wrong argument kind, a wrong segment kind and a negative or non-integer index are decode errors.

### 3.7 Envelopes per Transport

| Transport | What carries a frame |
|-----------|----------------------|
| HTTP NDJSON | One frame object (section 3.1) per line |
| HTTP SSE | One frame object per `data:` event |
| WebSocket | A `WsMessage` (section 6.3); content travels in `StreamFrame` and `StreamPatch` messages rather than the object of section 3.1 |

## 4. Priority System

### 4.1 Priority Levels

`Priority` is a validated non-zero 8-bit value, so the range is 1 to 255 and zero cannot be constructed. The named levels are:

| Constant | Value | Typical use |
|----------|-------|-------------|
| `Priority::CRITICAL` | 100 | IDs, status flags, skeletons, completion and error frames |
| `Priority::HIGH` | 80 | Names, titles, key identifiers |
| `Priority::MEDIUM` | 50 | Main content, descriptions |
| `Priority::LOW` | 25 | Metadata, stats, counts |
| `Priority::BACKGROUND` | 10 | Historical data, logs, archives |

Any value in between is valid; `Priority::is_critical` is true from 100 upward.

### 4.2 Priority Assignment

All transports share one heuristic. A field name, matched case-insensitively, decides first:

| Priority | Field names |
|----------|-------------|
| 100 | `id`, `uuid`, `status`, `state`, `error`, `type`, `kind` |
| 80 | `name`, `title`, `label`, `email`, `username`, `description`, `message` |
| 50 | `content`, `body`, `value`, `data` |
| 25 | `created_at`, `updated_at`, `version`, `metadata` |
| 10 | `analytics`, `debug`, `trace`, `logs`, `history`, `comments`, `reviews` |

Any other value starts at 50 and is adjusted by depth (+20 at the top level, +10 at the second, -10 below the fifth) and by shape (long strings and large arrays and objects rank lower, short strings higher).

HTTP ranks each leaf value; a stream's priority rules override the heuristic by key. The WebSocket ranks top-level keys; a `priority_mapping` in the `StreamInit` options overrides the heuristic:

```json
{"max_frame_size": 65536, "client_fps": null, "priority_mapping": {"id": 100, "profile": 50, "logs": 10}}
```

On the WebSocket the server sends frames highest priority first and in a stable order within one priority, and nested structures do not inherit or override priorities. Priorities do not change after the plan is built.

### 4.3 Pacing

`client_fps` (a positive integer or `null`) sets a minimum interval between frames, and `FrameAck` messages feed an adaptive delay on the server. Both apply on the WebSocket only.

## 5. Path Addressing

### 5.1 JsonPath Text Form

The domain type `JsonPath` renders as text in HTTP frames and in logs:

```text
$.user.profile.bio      -> user.profile.bio
$.posts[0].title        -> posts[0].title
$["a.b"]                -> the key "a.b" at the root
```

Keys that are not plain identifiers use the quoted-segment form, so any key is expressible.

### 5.2 Array Form on the WebSocket

Patches on the WebSocket carry the path as an array of segments: a JSON string addresses an object key and a JSON integer addresses an array index.

```json
["users", 0, "name"]
```

`"0"` (a key) differs from `0` (an index). The empty array addresses the whole document.

### 5.3 Limits

A path has at most 128 segments (`MAX_PATCH_PATH_DEPTH`). Decoding does not check the length: a receiver refuses a longer path when it applies the patch (`PathTooDeep`) and drops the stream, and the server never plans one.

## 6. Transport Bindings

### 6.1 HTTP: NDJSON

`GET /pjs/sessions/{session_id}/streams/{stream_id}/frames/stream` answers with one frame object per line:

```http
HTTP/1.1 200 OK
Content-Type: application/x-ndjson
Cache-Control: no-cache
X-Total-Count: 3

{"stream_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","frame_type":"Skeleton","priority":100,"sequence":1,"timestamp":"2026-11-18T10:15:30.123456Z","payload":{"user":{"id":0}},"metadata":{}}
{"stream_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","frame_type":"Patch","priority":80,"sequence":2,"timestamp":"2026-11-18T10:15:30.125000Z","payload":{"patches":[{"path":"$.user.id","operation":"set","value":12345}]},"metadata":{}}
{"stream_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","frame_type":"Complete","priority":100,"sequence":3,"timestamp":"2026-11-18T10:15:30.200000Z","payload":{},"metadata":{}}
```

The route accepts the same query parameters as `GET .../frames` (`since_sequence`, `priority`, `limit`). It serializes one already-materialised page of at most 1002 frames (1000 patch frames, the skeleton and the completion), and encodes the whole page before it sends the first byte; it is not a live subscription. `Skeleton` and `Complete` frames are critical, so a `priority` filter of 100 or lower keeps them.

### 6.2 HTTP: Server-Sent Events

With `Accept: text/event-stream` each frame becomes one event. There are no `id:`, `event:` or `retry:` fields, so close the `EventSource` after the `Complete` frame:

```http
HTTP/1.1 200 OK
Content-Type: text/event-stream
Cache-Control: no-cache
X-Accel-Buffering: no

data: {"stream_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","frame_type":"Skeleton","priority":100,"sequence":1,"timestamp":"2026-11-18T10:15:30.123456Z","payload":{},"metadata":{}}

```

### 6.3 WebSocket

The WebSocket transport is where the priority stream is produced live. `create_websocket_router` serves the upgrade on `/ws`.

**Upgrade.** Clients offer the `pjs.v1` subprotocol. The server answers 400 to an upgrade that offers only other protocols; it serves one without a `Sec-WebSocket-Protocol` header as `pjs.v1`. The Rust and TypeScript clients require the server to select `pjs.v1`. An `Origin` header that is not in the allow-list gets 403, and the default list is empty. Authentication is opt-in: an API key or Bearer header for native clients, or a single-use ticket from `POST /pjs/ws/tickets` (`create_ws_ticket_router`) for browsers (see [WebSocket Authentication](../../SECURITY.md#websocket-authentication)).

**Messages.** Messages are `WsMessage` values: UTF-8 JSON in text frames, shaped `{"type": "<Variant>", "data": {...}}`. Binary frames are not part of the protocol.

| `type` | Direction | `data` fields |
|--------|-----------|---------------|
| `StreamInit` | client to server | `session_id`, `data` (the document to stream), `options` |
| `StreamFrame` | server to client | `session_id`, `frame_id`, `priority`, `payload`, `is_complete` |
| `StreamPatch` | server to client | `session_id`, `frame_id`, `priority`, `patches`, `is_complete` |
| `FrameAck` | client to server | `session_id`, `frame_id`, `processing_time_ms` |
| `StreamComplete` | server to client | `session_id` |
| `StreamCancel` | client to server | `session_id` |
| `Error` | both | `session_id` (or `null`), `error`, `code` |
| `Ping`, `Pong` | both | `timestamp` |

`options` accepts `max_frame_size` (required, at least 1024), `client_fps`, `priority_mapping` and `framing` (`"merge"` by default, or `"patch"`). Example `StreamInit`:

```json
{"type":"StreamInit","data":{"session_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","data":{"critical":{"id":1}},"options":{"max_frame_size":65536,"client_fps":null,"priority_mapping":null}}}
```

The server answers with the planned frames in priority order, each holding one priority, with `frame_id` counting from 0 and `is_complete: true` on the last, followed by `StreamComplete`:

- **Merge framing** (default): every frame is a `StreamFrame` whose `payload` holds top-level entries. The client shallow-merges each payload into its document.
- **Patch framing** (`"framing": "patch"`): every frame is a `StreamPatch` whose `patches` are `WirePatch` arrays (section 3.6).

```json
{"type":"StreamFrame","data":{"session_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11","frame_id":0,"priority":80,"payload":{"critical":{"id":1}},"is_complete":true}}
{"type":"StreamComplete","data":{"session_id":"0b9f6f0e-2f4c-4f0e-9d0c-6a3d1f6a9b11"}}
```

The server decodes messages above 2 KiB under a shared limit, so large `StreamInit` messages wait for one another.

Session ids are chosen by the client and scoped to its connection. Invalid options are answered with an `Error` message (code 400) and no session. The full error table and close codes are in `specs/websocket/067-websocket-wire-protocol/spec.md`.

### 6.4 HTTP: Stream Lifecycle

| Route | Effect |
|-------|--------|
| `POST /pjs/sessions` | Creates a session |
| `POST /pjs/sessions/{sid}/streams` | Creates a stream from `{"data": ...}` |
| `POST /pjs/sessions/{sid}/streams/{stid}/start` | Starts the stream |
| `POST /pjs/sessions/{sid}/streams/{stid}/generate-frames` | Generates all frames and completes the stream |
| `POST /pjs/sessions/{sid}/streams/{stid}/cancel` | Cancels an unfinished stream; 204 |
| `POST /pjs/sessions/{sid}/close` | Cancels the active streams and completes the session; 204 |

The read routes are `GET /pjs/sessions`, `GET /pjs/sessions/search`, `GET /pjs/sessions/{sid}` with its `/health`, `/stats` and (feature `compression`) `/dictionary` sub-routes, `GET /pjs/sessions/{sid}/streams/{stid}` with `/frames` and `/frames/stream`, `GET /pjs/stats` and `GET /pjs/health`. With the `metrics` feature there is also `GET /metrics`.

The session and stream read routes return summaries (identifiers, state, counters and timestamps), without stream documents, configuration or events. `GET /pjs/sessions/{sid}` also returns the stream ids; stream data is read from the `/frames` routes.

The stream creation body holds `data` only. `null` data is answered with 400, and an unknown field is rejected. So is, with 400, a document nested deeper than 64 arrays and objects, one that decodes to more than 128 MiB of memory, or one whose patch frames would take more than 64 MiB besides the values.

Rejected request bodies get the JSON error envelope; its `error` text is cut to 512 bytes.

**Authentication and ownership.** An auth layer protects every route except `/pjs/health` and `/metrics`. A session belongs to the principal that created it; other callers get 404 and do not see it in lists or stats. Without an auth layer all callers share all sessions (see [Session Ownership](../../SECURITY.md#session-ownership)).

**Frame order.** `generate-frames` accepts `priority_threshold` (default 10) and `max_frames` (1 to 1000, default 16; bounds the patch frames). It returns one `Skeleton`, at most `max_frames` patch frames and one `Complete`, with contiguous sequence numbers. Calling it again answers 409. With the `compression` feature it does not wait for dictionary training, so the `dictionary` route can answer 404 for a short time afterwards.

**Threshold.** The stream completes even when the threshold withholds values. A withheld value is absent from the skeleton and from the patches, so no placeholder can be mistaken for data. An object with nothing left inside is absent too, and an array is a single value, sent whole or not at all. A withheld root object has the skeleton `{}`; a withheld root array or scalar has the skeleton `null`.

**Limits and retention.** Only unfinished streams count against `max_concurrent_streams` (default 10). A session keeps its 100 most recently finished streams, without their source data. Older ones are removed with their frames and answer 404, so read the frames before 100 later streams finish.

**Session retention.** A closed or expired session stays for 5 minutes and is then removed with its frames and dictionary; it answers 404 and no longer counts in lists or stats. A session with a delivery in flight stays until the delivery ends. The in-memory repository holds 10,000 sessions and 1 GiB of stream data by default. A new session or stream above a limit removes closed and expired sessions without the 5 minute wait; if that is not enough, the answer is 503 with `Retry-After: 60`.

**Byte budget.** A stream is charged 8 KiB plus, while unfinished, an upper estimate of the memory of its document and of the frames built from it, and once completed the estimate of the frames. The estimate counts every value in memory and the full path of every patch, so it can be many times the JSON size, and documents well below the 10 MiB body limit can be refused (for example about 200,000 small objects). A session retains at most 256 MiB: creating a stream removes the oldest finished streams with their frames until the new one fits. A document that alone exceeds the bound answers 400; if the active streams leave no room the answer is 409 and nothing is removed.

**Admission budgets.** The request bodies being received or not decoded yet hold at most 256 MiB together, and so do the frame, session list, search, get-session and dictionary responses being sent (`PjsAppState::with_max_request_bytes`, `with_max_response_bytes`). One client (peer address, IPv6 by /64 prefix) holds at most a quarter of each, or a single larger body (`with_client_budget_divisor`). A request without room answers 503 with `Retry-After`. The client share applies only when the server reports the peer address (`serve_with_limits` or `into_make_service_with_connect_info::<SocketAddr>()`).

**Expiry.** A session past its expiry time reports `"state": "Expired"`, which `GET /pjs/sessions/search?state=Expired` accepts. Creating, starting and generating streams answer 409; `cancel` and `close` still work.

**Status codes.**

| Status | Cause |
|--------|-------|
| 400 | Invalid input, priority or path, or a refused document |
| 401 | Missing or invalid credentials (with an auth layer) |
| 404 | Unknown or removed session or stream |
| 409 | Operation not allowed in the current session or stream state, expired session, stream limit reached, concurrent modification |
| 500 | Internal failure |
| 503 | No room for new work: the session limit, the repository byte budget, or a request or response budget (with `Retry-After`) |

## 7. Client Implementation

### 7.1 State Management

A client keeps one document and applies each frame to it in arrival order. The TypeScript client in `crates/pjs-js-client` and the Rust `JsonReconstructor` follow this model. A minimal merge-framing client over the WebSocket:

```ts
type WsMessage =
  | { type: "StreamFrame"; data: { session_id: string; frame_id: number; priority: number; payload: Record<string, unknown>; is_complete: boolean } }
  | { type: "StreamComplete"; data: { session_id: string } }
  | { type: "Error"; data: { session_id: string | null; error: string; code: number } };

const document: Record<string, unknown> = {};

ws.onmessage = (event) => {
  const message = JSON.parse(event.data) as WsMessage;
  switch (message.type) {
    case "StreamFrame":
      Object.assign(document, message.data.payload); // shallow merge of top-level keys
      render(document, message.data.priority);
      break;
    case "StreamComplete":
      onComplete(document);
      break;
    case "Error":
      onError(message.data.code, message.data.error);
      break;
  }
};
```

For patch framing, apply each `WirePatch` with the operations of section 3.6 instead of `Object.assign`.

### 7.2 Progressive Rendering

Frames arrive highest priority first, so the first frames carry the data worth rendering immediately. Use the `priority` of each frame to decide how urgently to update the UI:

```js
function render(document, priority) {
  if (priority >= 100) {
    updateUIImmediate(document);
  } else if (priority >= 50) {
    requestAnimationFrame(() => updateUI(document));
  } else {
    requestIdleCallback(() => updateUI(document));
  }
}
```

## 8. Server Implementation

### 8.1 Priority Extraction

The server derives priorities from the heuristic of section 4.2. A WebSocket `priority_mapping` or a stream's priority rules override it by key.

### 8.2 Streaming Pipeline

The WebSocket server runs this pipeline for each `StreamInit`:

1. Validate the options and the session id (nil and duplicate ids are rejected).
2. Plan the frames: split an object root by top-level key, assign priorities, group by priority, and cap each frame at `max_frame_size`.
3. Check the plan against the per-connection budgets (live sessions, plan size, frame count, path depth).
4. Send the frames highest priority first, paced by `client_fps` and the adaptive delay fed by `FrameAck`.
5. Send `StreamComplete`; the session id is reusable afterwards.

Over HTTP, `generate-frames` plans and stores the frames (section 6.4), and the frame routes serialize what is stored (section 6.1). To embed the WebSocket server, mount `create_websocket_router` with an `AxumWebSocketTransport` as state (see `crates/pjs-core/examples/js_client_ws_fixture.rs`).

## 9. Performance Considerations

### 9.1 Benchmarks

Design targets for the approach, not measurements of a specific release (see `crates/pjs-bench` for measured numbers):

| Metric | Traditional JSON | PJS | Improvement |
|--------|-----------------|-----|-------------|
| Time to First Byte | 0ms | 0ms | Same |
| Time to First Render | 500ms | 50ms | 10x |
| Time to Interactive | 1000ms | 200ms | 5x |
| Memory Usage (10MB JSON) | 30MB | 10MB | 3x |
| CPU Usage | Baseline | 80% | 1.25x |

### 9.2 Optimization Strategies

1. **Batch small patches** to reduce frame overhead
2. **Compress paths** using dictionary encoding for repeated paths
3. **Use binary framing** (MessagePack, CBOR) for further size reduction
4. **Implement path prediction** based on access patterns
5. **Enable HTTP/2 multiplexing** for parallel patch streams

## 10. Security Considerations

### 10.1 Path Validation

Servers MUST validate all paths to prevent:

- Memory exhaustion from deep nesting (the reference implementation caps WebSocket patch paths at 128 segments)
- Patches addressing locations that do not exist in the document (a `set` into a missing array index is refused)

### 10.2 Size Limits

Recommended limits for implementations of this design:

- Maximum frame size: 1MB
- Maximum path depth: 100
- Maximum array size per frame: 10,000 items
- Maximum total patches: 100,000

The reference implementation enforces its own bounds, for example a WebSocket patch path of at most 128 segments, a per-connection cap of 64 live sessions, a 16 MiB outgoing byte budget per frame, and configurable HTTP connection limits (see `SECURITY.md`).

### 10.3 Authentication

PJS frames should be authenticated using standard transport security:

- HTTPS for HTTP transport
- WSS for WebSocket transport
- Include authentication tokens in initial handshake (sections 6.3 and 6.4)

## 11. Examples

### 11.1 E-commerce Product Listing (WebSocket, merge framing)

The client asks for totals first, then products, then filters, by mapping top-level keys to priorities:

```json
{"type":"StreamInit","data":{"session_id":"7d1f2a40-6c8e-4b0a-9a55-1c0e4f3d2b10","data":{"total":1247,"products":[{"id":1,"title":"Phone A","price":999}],"filters":{"brand":["A","B"]}},"options":{"max_frame_size":65536,"client_fps":null,"priority_mapping":{"total":100,"products":80,"filters":25}}}}
```

The server replies in priority order:

```json
{"type":"StreamFrame","data":{"session_id":"7d1f2a40-6c8e-4b0a-9a55-1c0e4f3d2b10","frame_id":0,"priority":100,"payload":{"total":1247},"is_complete":false}}
{"type":"StreamFrame","data":{"session_id":"7d1f2a40-6c8e-4b0a-9a55-1c0e4f3d2b10","frame_id":1,"priority":80,"payload":{"products":[{"id":1,"title":"Phone A","price":999}]},"is_complete":false}}
{"type":"StreamFrame","data":{"session_id":"7d1f2a40-6c8e-4b0a-9a55-1c0e4f3d2b10","frame_id":2,"priority":25,"payload":{"filters":{"brand":["A","B"]}},"is_complete":true}}
{"type":"StreamComplete","data":{"session_id":"7d1f2a40-6c8e-4b0a-9a55-1c0e4f3d2b10"}}
```

In merge framing the unit of splitting is the top-level key, so `products` arrives as one value. Use patch framing when the client should update parts of a nested structure.

### 11.2 Real-time Dashboard (WebSocket, patch framing)

Setting `"framing": "patch"` makes the server send `StreamPatch` messages. Each patch is `[op, path, arg]`:

```json
{"type":"StreamInit","data":{"session_id":"c2b7f0de-3a41-4d6e-8f10-5b9e7a1c4d22","data":{"metrics":{"errors":3,"requests":1200},"logs":["boot"]},"options":{"max_frame_size":65536,"client_fps":30,"priority_mapping":{"metrics":100,"logs":10},"framing":"patch"}}}
```

```json
{"type":"StreamPatch","data":{"session_id":"c2b7f0de-3a41-4d6e-8f10-5b9e7a1c4d22","frame_id":0,"priority":100,"patches":[["merge",[],{"metrics":{"errors":3,"requests":1200}}]],"is_complete":false}}
{"type":"StreamPatch","data":{"session_id":"c2b7f0de-3a41-4d6e-8f10-5b9e7a1c4d22","frame_id":1,"priority":10,"patches":[["merge",[],{"logs":["boot"]}]],"is_complete":true}}
{"type":"StreamComplete","data":{"session_id":"c2b7f0de-3a41-4d6e-8f10-5b9e7a1c4d22"}}
```

The client acknowledges each frame so the server can adapt its pacing:

```json
{"type":"FrameAck","data":{"session_id":"c2b7f0de-3a41-4d6e-8f10-5b9e7a1c4d22","frame_id":0,"processing_time_ms":4}}
```

### 11.3 Reading Frames over HTTP

```bash
curl -N -H 'Accept: application/x-ndjson' \
  http://localhost:3000/pjs/sessions/$SESSION_ID/streams/$STREAM_ID/frames/stream
```

Each output line is one frame object as in section 3.1. Use `Accept: text/event-stream` to receive the same frames as SSE events.

## 12. Reference Implementation

Reference implementations are available at:

- Rust: [github.com/bug-ops/pjs](https://github.com/bug-ops/pjs)

## 13. Appendices

### Appendix A: Media Types

`pjson-rs` 0.11 registers no PJS-specific media type. HTTP responses use `application/x-ndjson` and `text/event-stream`; WebSocket messages are JSON text frames. A dedicated `application/pjs+json` type was part of the original draft and is not implemented.

### Appendix B: Related Standards

- RFC 7159 - JSON Data Interchange Format
- RFC 7540 - HTTP/2
- W3C Server-Sent Events

### Appendix C: Changelog

- v1.0-draft (2025-05): Initial draft specification
- 2026-11: Added the Implementation Status section describing where `pjson-rs` 0.8 differs from this draft
- 2026-12: Rewrote sections 3 to 8 and 11 to the shipped protocol (`WsMessage`, `WirePatch`, `JsonPath`, HTTP NDJSON and SSE framing); the draft design is no longer described (#794)
- 2026-12: Added the HTTP stream lifecycle (skeleton and completion frames, retention, expiry, status codes) and the shared priority heuristic
- 2026-12: Updated for 0.9.0: WebSocket upgrade (`pjs.v1`, authentication), HTTP routes and session ownership
- 2026-12: Updated for 0.10.0: HTTP session retention, byte budget and the `503` status
- 2026-12: Updated for 0.11.0: request and response admission budgets, document limits, summary responses and asynchronous dictionary training
