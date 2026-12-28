---
aliases:
  - WebSocket upgrade authentication
tags:
  - sdd
  - spec
  - websocket
  - security
created: 2026-12-07
status: implemented
priority: P2
issue: "#827, #835, #905"
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
code:
  - crates/pjs-core/src/infrastructure/websocket/ticket.rs
  - crates/pjs-core/src/domain/ports/ticket_store.rs
  - crates/pjs-core/src/infrastructure/websocket/upgrade.rs
  - crates/pjs-core/src/infrastructure/websocket/protocol.rs
  - crates/pjs-core/src/infrastructure/websocket/server.rs
  - crates/pjs-core/src/infrastructure/websocket/client.rs
verified: 2026-12-15
---

# Spec 081: WebSocket upgrade authentication and `pjs.v1`

## Overview

**Problem.** Browsers cannot set headers on a WebSocket upgrade, native clients had no credential API, and the wire protocol had no version.

**Goal.** Authenticate upgrades by header credential or single-use ticket and version the protocol by subprotocol.

**Out of scope.** A shared-backend ticket store adapter, binding a ticket to token expiry, per-message authorization.

## User Stories

- As a browser app I fetch a ticket over authenticated HTTP and connect with it.
- As a Rust consumer I send a bearer token or API key on the upgrade.

## Functional Requirements

### FR-001 Subprotocol

WHEN the upgrade has no `Sec-WebSocket-Protocol` header THE SYSTEM SHALL accept it as v1. WHEN the header lacks `pjs.v1` THE SYSTEM SHALL answer 400 `{"error":"unsupported subprotocol","supported":["pjs.v1"]}`. Only `pjs.v1` is ever selected. The Rust and JS clients offer it and fail if it is not selected.

### FR-002 Ticket issuance

`create_ws_ticket_router(Arc<impl TicketStore>)` serves `POST /pjs/ws/tickets` returning `{"ticket","expires_in_seconds"}` with `Cache-Control: no-store`. The application mounts it behind its auth and rate-limit layers; unprotected, anyone gets tickets. A ticket is 32 random bytes (base64url), stored as a SHA-256 digest, valid at most 30 s (`TicketTtl`); capacity is 1024 by default. `TicketQuota` (default 8, not above capacity) limits live tickets per authenticated principal (429 with `Retry-After`); a full store answers 503 with `Retry-After`. `Anonymous` issuers have no quota. Expired entries are purged before refusal.

### FR-003 Redemption

`WsTicketLayer::tickets_only(store)` or `with_header_auth(store, layer)` wraps `/ws`. Exactly one `pjs.ticket.<t>` offer (in a list of at most 8 entries and 4 KiB) is consumed atomically; concurrent redemption succeeds once. The ticket is removed from the forwarded headers, never echoed or logged, and its owner `Principal` is inserted into request extensions. Without a ticket offer the header layer decides, or `tickets_only` answers 401. Native clients using header credentials therefore need `with_header_auth`.

### FR-004 Client credentials

`UpgradeCredential::{Bearer, ApiKey}(SecretToken)` via `with_credential`; `SecretToken` is 1..=16 KiB of visible ASCII, zeroized and redacted in `Debug`. By default (`CredentialTransport::TlsOrLoopback`) a credential over `ws` to a non-loopback host fails before any I/O; `AllowPlaintext` opts out.

### FR-005 JS client

`webSocketTicket?: () => Promise<string>` is called once per connect; the value must match `^[A-Za-z0-9_-]{1,512}$`. Custom headers cannot be sent over a browser WebSocket and are rejected ([[073-js-client-core/spec|073]]).

### FR-006 Ticket store port

`domain::ports::TicketStore` is the only way the router and the layer reach tickets; `WsTicketStore` is the default in-process adapter. `insert(TicketDigest, Principal)` returns the granted `TicketTtl` (1 to 30 s) or `QuotaExceeded`, `Full` or `Unavailable`; `consume(TicketDigest)` returns the owner or nothing. An implementation SHALL consume atomically and at most once across all instances sharing its backend, never return an expired entry, return the owner unchanged, bound the entries and the quota per authenticated owner, count a repeated insert of one digest once (against the latest owner), stay consistent when a call is dropped, and bound its own waiting. A `TicketDigest` is created by the crate only, so a store never receives a ticket. WHEN the store fails or a call takes over 5 s THE SYSTEM SHALL answer 503 `{"error":"ticket store is unavailable"}`, forward nothing, not fall back to header authentication, and log the source without sending it. A networked store costs one call per ticket-bearing upgrade before authentication, so the application rate-limits the upgrade route too.

## Non-Functional Requirements

### NFR-SEC-001

Secrets never appear in logs, errors or `Debug`.

### NFR-SEC-002

Ticket memory is bounded by capacity. Behind a foreign auth layer all callers are `Anonymous` and one of them can fill the store, so that layer must rate-limit the route.

## Edge Cases and Errors

| Case | Behaviour |
|---|---|
| Expired, reused or unknown ticket | 401 |
| Two ticket entries or an oversized offer | 401 |
| Ticket store failure or a call over 5 s, on issuance or redemption | 503, no `Retry-After` |
| Server without `pjs.v1` | new clients refuse the connection |

## Success Criteria

- `tests/batch25_ws_ticket_acceptance.rs`, `tests/batch25_ws_protocol_acceptance.rs` and `tests/websocket_upgrade_acceptance.rs` pass.

## Agent Boundaries

- Always: store digests only; consume a ticket before forwarding.
- Ask first: lengthening the TTL or changing the store port contract.
- Never: put a ticket or credential in a URL or log.

## Open Questions

- No shared-backend adapter ships; the default store is per process.
- Ticket expiry uses the monotonic `Instant`, so wall-clock steps do not change it; like the delivery lease, `Instant` may not advance while the system is suspended (#909).

## See Also

[[081-websocket-upgrade-auth-subprotocol/plan|plan]], [[066-websocket-server-transport/spec|066]], [[007-http-auth-middleware/spec|007]], [[080-websocket-wss-client/spec|080]]
