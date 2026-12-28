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

`domain/ports/ticket_store.rs` holds the statically dispatched `TicketStore` port, `TicketDigest` and `TicketTtl`; `websocket/ticket.rs` the in-process adapter `WsTicketStore` (one mutex makes redemption exactly-once), ticket generation, the router and the tower layer; `websocket/upgrade.rs` the client credential types; `protocol.rs` `PJS_SUBPROTOCOL_V1`.

## Contracts

| Item | Preconditions | Postconditions | Undefined behaviour |
|---|---|---|---|
| `SecretToken::new` | any string | `Ok` iff 1..=16 KiB visible ASCII | none |
| `WsTicketStore::issue(principal)` | none | a ticket, `QuotaExceeded` (authenticated only) or `Full`; existing tickets stay valid | none |
| `WsTicketLayer` | upgrade request | one valid unused ticket is consumed and forwarded with its principal, else 401 or the header layer; 503 if the store fails or takes over 5 s | none |
| `TicketStore` | digest made by the crate | as FR-006 | none |
| `/ws` upgrade | none | as FR-001 | none |

## Deviations

- Public error and handle types not named in the plan: `TicketIssueError`, `TicketTtlOutOfRange`, `QuotaExceedsCapacity`, `IssuedTicket`, `WsTicket`, `RejectAll`, `RejectService`, `WsTicketService`, `SecretTokenError`, `ConnectError`, `TrustRootsError`.
- `Cache-Control: no-store` on the ticket response (architect approved).
- The port is declared by hand rather than with `gat_port!`, which fixes the error type to `DomainError`.
