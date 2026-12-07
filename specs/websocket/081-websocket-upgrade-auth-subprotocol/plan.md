---
tags:
  - sdd
  - plan
  - websocket
created: 2026-12-07
status: implemented
related:
  - "[[081-websocket-upgrade-auth-subprotocol/spec|spec]]"
---

# Technical Plan: upgrade authentication (as built)

## Architecture

`websocket/ticket.rs` holds the store, router and tower layer (one mutex makes redemption exactly-once); `websocket/upgrade.rs` the client credential types; `protocol.rs` `PJS_SUBPROTOCOL_V1`. There is no store port; the store is in-process.

## Contracts

| Item | Preconditions | Postconditions | Undefined behaviour |
|---|---|---|---|
| `SecretToken::new` | any string | `Ok` iff 1..=16 KiB visible ASCII | none |
| `WsTicketStore::issue(principal)` | none | a ticket, `QuotaExceeded` (authenticated only) or `Full`; existing tickets stay valid | none |
| `WsTicketLayer` | upgrade request | one valid unused ticket is consumed and forwarded with its principal, else 401 or the header layer | none |
| `/ws` upgrade | none | as FR-001 | none |

## Deviations

- Public error and handle types not named in the plan: `TicketIssueError`, `TicketTtlOutOfRange`, `QuotaExceedsCapacity`, `IssuedTicket`, `WsTicket`, `RejectAll`, `RejectService`, `WsTicketService`, `WsTicketStore::with_clock`, `SecretTokenError`, `ConnectError`, `TrustRootsError`.
- `Cache-Control: no-store` on the ticket response (architect approved).
