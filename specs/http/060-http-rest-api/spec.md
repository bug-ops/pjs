---
aliases:
  - HTTP REST API
  - PJS REST route table
tags:
  - sdd
  - spec
  - http
  - axum
  - rest
created: 2026-11-15
status: implemented
priority: P2
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
  - "[[061-http-middleware-stack/spec|HTTP middleware stack]]"
  - "[[063-http-streaming-negotiation/spec|Streaming and negotiation]]"
  - "[[017-axum-error-http-status-mapping/spec|Error to status mapping]]"
  - "[[008-cursor-pagination-active-sessions/spec|Cursor pagination]]"
  - "[[007-http-auth-middleware/spec|Auth middleware]]"
code:
  - crates/pjs-core/src/infrastructure/http/axum_adapter.rs
  - crates/pjs-core/src/infrastructure/http/handlers/mod.rs
  - crates/pjs-core/src/infrastructure/http/handlers/sessions.rs
  - crates/pjs-core/src/infrastructure/http/handlers/streams.rs
  - crates/pjs-core/src/infrastructure/http/handlers/health.rs
  - crates/pjs-core/src/infrastructure/http/handlers/dictionary.rs
verified: 2026-12-07
---

# HTTP REST API (route table, DTOs, errors, router constructors)

> [!info] Scope
> As-built description of the `pjson-rs` axum adapter: routes, request/response DTOs, error envelope, application state and router constructors. Cross-cutting layers (timeouts, rate limit, auth, security headers) are in [[061-http-middleware-stack/spec|061]]; the incremental frame endpoint is detailed in [[063-http-streaming-negotiation/spec|063]].

## Overview

**Problem.** Embedders need a ready-made CQRS-backed REST surface for session and stream lifecycle without writing handlers.

**Goal.** `create_pjs_router*` returns an `axum::Router<PjsAppState<R, P, F>>` that exposes the routes below, mapping application errors to a uniform JSON error envelope.

**Out of scope.** Live push (see [[066-websocket-server-transport/spec|066]]), the Prometheus endpoint ([[065-http-prometheus-metrics/spec|065]]).

Feature gate: the whole `infrastructure::http` module requires `http-server` (`infrastructure/mod.rs`).

## User Stories

- As an embedder I mount the router, supply repository, publisher and (optionally) frame-store implementations, and get sessions and streams over HTTP.
- As an operator I restrict CORS origins and optionally add rate limiting and API-key auth via constructor variants.
- As a client developer I get a stable JSON error body and 4xx codes for bad ids and parameters.

## Functional Requirements

### FR-001 Route table

The router shall expose exactly the routes below. Public routes carry no auth layer; protected routes receive the auth layer when an `*_with_auth` constructor is used.

| Method | Path | Handler | Group | Response |
|---|---|---|---|---|
| GET | `/pjs/health` | `system_health` | public | `{"status":"healthy","version":<crate version>,"features":["pjs_streaming","axum_integration","gat_handlers"]}` |
| GET | `/metrics` | `metrics_handler` (feature `metrics`) | public | Prometheus text, see [[065-http-prometheus-metrics/spec|065]] |
| POST | `/pjs/sessions` | `create_session` | protected | `CreateSessionResponse` |
| GET | `/pjs/sessions` | `list_sessions` | protected | `SessionsResponse` (query: `limit`, `offset`) |
| GET | `/pjs/sessions/search` | `search_sessions` | protected | `SessionsResponse` (query: `state`, `sort_by`, `sort_order`, `limit`, `offset`) |
| GET | `/pjs/sessions/{session_id}` | `get_session` | protected | `SessionResponse` |
| GET | `/pjs/sessions/{session_id}/health` | `session_health` | protected | `SessionHealthResponse` |
| GET | `/pjs/sessions/{session_id}/stats` | `get_session_stats` | protected | `SessionStatsResponse` |
| POST | `/pjs/sessions/{session_id}/streams` | `create_stream` | protected | `{"stream_id":..,"status":"created"}` |
| GET | `/pjs/sessions/{session_id}/streams/{stream_id}` | `get_stream` | protected | `StreamResponse` |
| POST | `/pjs/sessions/{session_id}/streams/{stream_id}/start` | `start_stream` | protected | `{"stream_id":..,"status":"started"}` |
| POST | `/pjs/sessions/{session_id}/streams/{stream_id}/generate-frames` | `generate_frames` | protected | `GenerateFramesResponse` |
| GET | `/pjs/sessions/{session_id}/streams/{stream_id}/frames` | `get_stream_frames` | protected | `FramesResponse` (query: `since_sequence`, `priority`, `limit`) |
| GET | `/pjs/sessions/{session_id}/streams/{stream_id}/frames/stream` | `stream_stream_frames` | protected | NDJSON or SSE body, see 063 |
| GET | `/pjs/stats` | `get_system_stats` | protected | `SystemStatsResponse` |
| POST | `/pjs/sessions/{session_id}/close` | close session | protected | 204 |
| POST | `/pjs/sessions/{session_id}/streams/{stream_id}/cancel` | cancel stream | protected | 204 |
| GET | `/pjs/sessions/{session_id}/dictionary` | `get_session_dictionary` (features `compression`, not wasm32) | protected | `application/zstd-dictionary` bytes |

Code: `axum_adapter.rs` (`public_routes`, `protected_routes`). Note `/pjs/sessions/search` coexists with `/pjs/sessions/{session_id}`; the static segment wins in axum routing.

Every `{session_id}` route is reachable only by the session's owner: another principal gets the same 404 as for an unknown session and no state changes. List, search and `/pjs/stats` cover only the caller's sessions. Without an auth layer (or behind a foreign one that sets no `Principal`) every caller is `Anonymous`, one trust domain (#824, [[007-http-auth-middleware/spec|007]] FR-012). With feature `websocket-server`, the ticket route is a separate router ([[081-websocket-upgrade-auth-subprotocol/spec|081]]).

### FR-002 Router constructors

The crate shall provide these constructors; all end in `apply_common_layers` ([[061-http-middleware-stack/spec|061]]).

| Constructor | CORS | Rate limit | Auth | Gate |
|---|---|---|---|---|
| `create_pjs_router()` | `HttpServerConfig::default()` (`http://localhost:3000`) | no | no | - |
| `create_pjs_router_with_config(&cfg)` | `cfg` | no | no | - |
| `create_pjs_router_with_rate_limit(rl)` | default | yes | no | - |
| `create_pjs_router_with_rate_limit_and_config(&cfg, rl)` | `cfg` | yes | no | - |
| `create_pjs_router_with_auth(&cfg, auth)` | `cfg` | no | any `Layer<Route>` | `http-server` |
| `create_pjs_router_with_rate_limit_and_auth(&cfg, rl, auth)` | `cfg` | yes | any `Layer<Route>` | `http-server` |

Config-taking variants return `Result<Router, PjsError>`; `create_pjs_router()` returns the router directly. Status: done.

### FR-003 CORS configuration

When `HttpServerConfig::allowed_origins` is empty, the CORS layer shall deny all cross-origin requests; when it is `["*"]` it shall allow any origin; when it mixes `"*"` with explicit origins or contains an unparseable origin, router construction shall fail with `PjsError::HttpError`. Allowed methods are `GET` and `POST`, allowed headers `content-type`, `authorization` and `x-pjs-api-key`, exposed headers `retry-after`, `x-ratelimit-limit`, `x-ratelimit-remaining`, `x-ratelimit-reset` and `x-total-count`, `max_age` 3600 s, credentials are never enabled. Origins match by case-sensitive byte equality. `HttpServerConfig` is `#[non_exhaustive]`; `Default` is development-only. Code: `build_cors_layer_from_origins` (shared with [[064-http-axum-extension/spec|064]]).

### FR-004 Session creation

When `POST /pjs/sessions` receives `CreateSessionRequest { max_concurrent_streams?, timeout_seconds?, client_info? }`, the handler shall default `max_concurrent_streams` to 10 and `timeout_seconds` to 3600, record the `User-Agent` header (also without `client_info`; truncated to 256 bytes), and return `{ session_id, expires_at }` where `expires_at = now + timeout_seconds` (an absolute lifetime; activity does not extend it). The handler rejects `max_concurrent_streams` outside `1..=MAX_CONCURRENT_STREAMS_PER_SESSION` (1000), `timeout_seconds == 0`, and `timeout_seconds > MAX_SESSION_TIMEOUT_SECONDS` (604 800, seven days) with `ApplicationError::Validation` (HTTP 400). `SessionConfig` has no `enable_compression` field (#760); `ip_address` is always `None`.

### FR-005 Stream lifecycle

- `POST .../streams` takes `StartStreamRequest { data: JsonData }`; unknown fields, including the former `priority_threshold` and `max_frames`, are rejected with 400 and the JSON error envelope (#894). Ownership is checked first, then a `null` payload is rejected with 400.
- `POST .../start` starts the stream.
- `POST .../generate-frames` takes an optional body `GenerateFramesRequest { priority_threshold?, max_frames? }`; defaults are `Priority::BACKGROUND` and 16; `max_frames == 0` or `> MAX_FRAMES_PER_REQUEST` (1000) yields 400; an invalid priority yields 400. It returns `[Skeleton, Patch x k, Complete]` and completes the stream, also when the threshold withheld values; a repeat or a concurrent call is 409. A large response is encoded off the async worker ([[055-application-commands/spec|055]] FR-006); body and content type do not depend on where.
- Delivery is store-then-commit and survives client disconnect ([[055-application-commands/spec|055]] FR-006): a failed frame store leaves the stream retryable; after a 30 s wall-limit timeout the stream answers 409 until the 35 s lease expires. Frames of an in-flight delivery may be visible to `GET .../frames` and are removed on rollback, so clients read after `generate-frames` returns.
- `POST .../streams` is 409 when active streams equal the limit. Beyond 100 finished streams per session the earliest finished are evicted with their frames and answer 404. Create, start and generate need an unexpired session (409); cancel and close do not.
- Session retention: `PjsAppState::with_stores` spawns a task that every 60 s, first one interval after start, evicts sessions closed or expired for 5 minutes ([[055-application-commands/spec|055]] FR-014); it holds a `Weak` handler and stops with the state, and without a Tokio runtime it is not started. An evicted session answers 404. `POST /pjs/sessions` above the repository's session limit, with nothing to evict, answers 503 with `Retry-After: 60`.
- Byte budget: `POST .../streams` answers 400, in the JSON error envelope, for a document that needs more than `MAX_DESERIALIZE_BYTES` (128 MiB) when decoded ([[042-domain-crate-contract-and-value-objects/spec|042]] FR-042-009) and for a document above the session or repository byte bound, 409 when the active streams leave no room, and 503 with `Retry-After: 60` when the repository bound is reached and evicting ended sessions does not help ([[053-stream-session-aggregate/spec|053]] FR-003, [[057-in-memory-repositories/spec|057]] FR-002).
- A request refused for lack of capacity (`DomainError::ResourceExhausted` mapped to 503) is logged at `warn` with its reason, at most once per 60 s, with the number of lines suppressed since the previous one (#1014).
- `GET` session list, search, session and stream return summaries ([[056-application-queries-dto/spec|056]] FR-012) without stream documents, configuration, events or the session owner; `GET .../{session_id}` adds `stream_ids`. Stream data is read from the frame routes.
- `GET .../frames` returns a `FramesResponse` page; an invalid `priority` yields 400.
- Response budget: the bodies of `generate-frames`, `GET .../frames`, `.../frames/stream`, the session list, search, `GET .../{session_id}` and `GET .../{session_id}/dictionary` are encoded into segments of at most 64 KiB that take their capacity from one byte budget per `PjsAppState`, shared by its clones (`DEFAULT_MAX_RESPONSE_BYTES` = 256 MiB; `with_max_response_bytes`). A segment returns its share when the transport has written or copied it, so a connection may hold about 400 KiB of transport buffer beyond the budget. The budget is never waited for: a body without room is answered with 503 and `Retry-After: 60`. A refused `generate-frames` has already delivered the stream: a repeat is 409 and the frames are read with `GET .../frames`, as the message says. The buffered routes send `Content-Length`; their bytes and `Content-Type` are those of `serde_json`.
- `POST .../streams` also answers 400 for a document whose patch frames would take more than `MAX_STREAM_PATCH_OVERHEAD_BYTES` (64 MiB) besides the values ([[053-stream-session-aggregate/spec|053]] FR-003).
- Request budget: the bodies of the session creation, stream creation and `generate-frames` routes take their capacity, as they arrive and whatever `Content-Length` says, from one byte budget per `PjsAppState`, shared by its clones (`DEFAULT_MAX_REQUEST_BYTES` = 256 MiB; `with_max_request_bytes`). Capacity grows in powers of two, so a body holds up to twice its size; the share returns when the body is dropped, for a stream creation after its document is decoded. The budget is never waited for: a body without room is answered with 503 and `Retry-After: 60`. A request refused for its headers is not read and takes nothing; transport buffers are outside the budget.
- Client share: of each of the two budgets one client may hold a `divisor`th (4 by default; `with_client_budget_divisor`), except that a body which is all its client holds is bounded by the budget only, so the largest legitimate one passes. Above that the answer is the same 503. A client is the peer address from `ConnectInfo<SocketAddr>`, grouped as `serve_with_limits` groups connections (IPv6 by /64, IPv4-mapped as IPv4); forwarded headers are not read. Without `ConnectInfo` (plain `axum::serve`) no client is limited; behind a proxy set the divisor to 1. An entry per client exists only while it holds bytes of the budget.

### FR-006 Query parameter validation

`state`, `sort_by`, `sort_order` on `/pjs/sessions/search` are taken as raw strings and parsed inside the handler so that failures use the JSON error envelope instead of axum's plain-text `Query` rejection. Accepted values: `state` in `Initializing|Active|Closing|Completed|Expired` (case-sensitive); `sort_by` in `created_at|updated_at|stream_count|total_bytes`; `sort_order` in `asc|ascending|desc|descending`. Empty strings are rejected. Absent parameters mean "no filter / default order". Path ids are parsed to `SessionId`/`StreamId`; failures give `InvalidSessionId`/`InvalidStreamId` (400).

### FR-007 Error envelope and status mapping

Every `PjsError` shall render as `{"error": "<message>"}` with the status below. A message longer than 512 bytes is cut at a character boundary and `...` is appended, because several variants quote what the client sent.

| Error | Status |
|---|---|
| `Application(NotFound)` | 404 |
| `Application(Validation)` | 400 |
| `Application(Authorization)` | 401 |
| `Application(Concurrency)` / `Application(Conflict)` | 409 |
| `Application(Domain)` | by variant, see [[017-axum-error-http-status-mapping/spec\|017]] FR-006 |
| `Application(Logic)` | 500 |
| `InvalidSessionId`, `InvalidStreamId`, `InvalidPriority`, `InvalidSessionState`, `InvalidSortField`, `InvalidSortOrder`, `InvalidBody` | 400 |
| `HttpError` | 500 |

`PjsError::HttpError` payloads reachable from requests must be generic client-safe text; internal errors are logged server-side (invariant documented on the variant).

### FR-008 Dictionary endpoint

`GET /pjs/sessions/{id}/dictionary` returns 200 with `Content-Type: application/zstd-dictionary` and `Cache-Control: private, max-age=300` when a dictionary is trained; 404 (plain text `dictionary not yet trained`) when absent; 400 for a malformed id; 500 with generic text on store failure. `PjsAppState::new` wires `NoopDictionaryStore`, so the route answers 404 until `with_dictionary_store` is used.

### FR-009 Cancel stream

`POST /pjs/sessions/{session_id}/streams/{stream_id}/cancel` shall answer 204 for an active stream (expired session allowed), 409 for a finished one and 404 for an unknown one (#861).

### FR-010 Close session

`POST /pjs/sessions/{session_id}/close` shall answer 204 for an `Active` or expired session not yet closed: active streams are cancelled and the dictionary evicted; a repeat is 409, an unknown session 404 (#861).

## Non-Functional Requirements

- NFR-SEC-001: request bodies are capped at 10 MiB (`DefaultBodyLimit`), see 061.
- NFR-SEC-002: list/page endpoints are bounded by `MAX_PAGINATION_LIMIT`/`MAX_PAGINATION_OFFSET` (`domain::config::limits`), and frame pages by `MAX_FRAMES_PER_REQUEST`.
- NFR-TEST-001: `tests/http_axum_endpoints.rs`, `http_dto_serialization.rs` and unit tests in `axum_adapter.rs` cover routes, DTO shapes, CORS construction and the error mapping.

## Data Model

| Type | Role |
|---|---|
| `PjsAppState<R, P, F = InMemoryFrameStore>` | `Arc`-held `SessionCommandHandler`, `SessionQueryHandler`, `StreamQueryHandler`, `SystemQueryHandler`, `Arc<dyn DictionaryStore>` and the response and request budgets; constructors `new(repository, publisher)`, `with_dictionary_store`, `with_stores`; builders `with_max_response_bytes(NonZeroUsize)`, `with_max_request_bytes(NonZeroUsize)` and `with_client_budget_divisor(NonZeroUsize)`. Router constructors, handlers and extractors are generic over `F` |
| `HttpServerConfig { allowed_origins }` | CORS allow-list |
| `CreateSessionRequest`/`Response`, `StartStreamRequest`, `GenerateFramesRequest`/`Response`, `SessionHealthResponse` | JSON DTOs |
| `PaginationParams`, `SearchSessionsParams`, `FrameQueryParams` | Query DTOs |
| `PjsError` | `Application`, `InvalidSessionId`, `InvalidStreamId`, `InvalidPriority`, `InvalidSessionState`, `InvalidSortField`, `InvalidSortOrder`, `InvalidBody`, `HttpError` |

## Edge Cases and Errors

| Case | Behaviour |
|---|---|
| Unknown session or stream | 404 via `ApplicationError::NotFound` |
| Bad UUID in path | 400 `Invalid session ID`/`Invalid stream ID` |
| `?sort_by=` (empty) | 400 |
| `null` stream data | 400 |
| Rejected JSON body (`POST /pjs/sessions`, `.../streams`, `.../generate-frames`) | JSON error envelope (`PjsError::InvalidBody`): 400 for malformed or mistyped JSON, 415 for a non-JSON `Content-Type`, 413 for an oversized body (#1000) |
| `generate-frames` with no body | defaults used |

## Success Criteria

- Every route in FR-001 answers with the documented status on the happy path and on bad ids.
- Router construction fails closed on invalid CORS config.

## Agent Boundaries

- Always: keep DTOs free of domain internals; route new handlers through `protected_routes` unless deliberately public.
- Ask first: adding a public (unauthenticated) route; changing the error envelope shape.
- Never: put `Display` text of foreign errors into `PjsError::HttpError`.

## Open Questions

- `ApplicationError::Authorization` maps to 401 rather than 403.
- `README.md` and `CLAUDE.md` list an `http-client` feature; no such feature or `reqwest` dependency exists in `crates/pjs-core/Cargo.toml` (see [[069-transport-features-and-limits/spec|069]]).
- Session-search filters `created_after`, `created_before`, `client_info`, `has_active_streams` exist on `SessionFilters` but the HTTP handler always passes `None`.
- Cursor pagination is not implemented; offset/limit only ([[008-cursor-pagination-active-sessions/spec|008]]).

## See Also

- [[061-http-middleware-stack/spec|HTTP middleware stack]], [[063-http-streaming-negotiation/spec|Streaming]], [[065-http-prometheus-metrics/spec|Metrics]]
- `docs/architecture/SPECIFICATION.md` (informative protocol description), `README.md`
