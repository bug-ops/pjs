---
aliases:
  - wss client
tags:
  - sdd
  - spec
  - websocket
  - security
created: 2026-12-07
status: implemented
priority: P2
issue: "#826"
related:
  - "[[constitution]]"
  - "[[MOC-specs]]"
code:
  - crates/pjs-core/src/infrastructure/websocket/tls.rs
  - crates/pjs-core/src/infrastructure/websocket/client.rs
  - crates/pjs-core/src/infrastructure/websocket/upgrade.rs
verified: 2026-12-25
---

# Spec 080: WebSocket `wss` client

## Overview

**Problem.** The Rust client had no defined TLS behaviour and no post-quantum key exchange guarantee.

**Goal.** `PjsWebSocketClient` connects to `wss` URLs over TLS 1.3, preferring `X25519MLKEM768`, with an opt-in strict mode that requires it.

**Out of scope.** Server-side TLS, certificate pinning, an insecure-verifier option.

## User Stories

- As a consumer I connect to `wss://` with platform roots or my private CA.

## Functional Requirements

### FR-001 TLS configuration

TLS is part of `websocket-client`. The client builds its own rustls `ClientConfig` with the aws-lc-rs provider, restricted to TLS 1.3 (also when other crates enable TLS 1.2), lazily on the first `wss` connect, and caches it. The `ws` path is unchanged.

### FR-002 Trust roots

`with_trust_roots(TrustRoots)`: `Platform` (default, loaded off the async worker) or `Custom(CustomRoots)` built by `from_der` or `from_pem` from raw bytes; at least one anchor must parse. No rustls type appears in the public API.

### FR-003 Failure

TLS failures surface as `ConnectionFailed` with a redacted URL and a typed source. There is no plaintext fallback and no redirect following. TCP, TLS and upgrade share `connect_timeout` (default 30 s).

### FR-004 Key exchange mode

`with_key_exchange(KeyExchange)` selects `PreferPostQuantum` (default; offers `X25519MLKEM768` first and still accepts classical groups; after the TLS handshake and before any byte of the upgrade request the client logs at most one `warn` per connection, carrying only the negotiated `NamedGroup`, when that group is not an ML-KEM hybrid (`X25519MLKEM768`, `secp256r1MLKEM768`), so a refused or stalled upgrade is reported too, see #963, #969) or `RequirePostQuantum` (offers only `X25519MLKEM768`). `KeyExchange` is `#[non_exhaustive]`; the setter resets the cached TLS config. Under `RequirePostQuantum` a server without the hybrid group makes `connect` fail with `ConnectionFailed` and source `ConnectError::TlsHandshake` (rustls `AlertReceived(HandshakeFailure)`); the client cannot distinguish this cause from other handshake failures, so there is no dedicated variant (#904).

### FR-005 Post-quantum certificate chains

A private CA and leaf signed with ML-DSA-44, -65 or -87, supplied through `TrustRoots::Custom`, verify and connect (#904).

## Non-Functional Requirements

### NFR-SEC-001

No application byte is sent before a verified TLS 1.3 handshake. `ring` stays out of the dependency graph.

### NFR-SEC-002

Residual post-quantum risk: under the default `PreferPostQuantum`, peers without ML-KEM get a classical key exchange, reported only by a `warn` log after the TLS handshake (#963, #969), and web PKI certificate signatures are classical because public CAs issue no ML-DSA certificates. `RequirePostQuantum` closes the key-exchange part only (#904; classical public-PKI certificates are tracked in #967).

## Edge Cases and Errors

| Case | Behaviour |
|---|---|
| TLS 1.2-only server | connection fails |
| Unknown CA | `ConnectionFailed`, TLS source |
| Scheme other than `ws`/`wss` | `InvalidUrl` |
| Empty or unparsable custom roots | `TrustRootsError` |

## Success Criteria

- `tests/batch25_wss_acceptance.rs`: a server accepting only `X25519MLKEM768` completes the handshake under Prefer without a `warn`; a classical-only server is logged, also when it refuses or stalls the upgrade, and is refused with `TlsHandshake` under `RequirePostQuantum`; an ML-DSA-44/65/87 chain under `TrustRoots::Custom` connects.

## Agent Boundaries

- Always: keep the explicit provider and the TLS 1.3 restriction.
- Ask first: adding trust options.
- Never: add an option that disables certificate verification.

## Open Questions

- Strict mode is opt-in; making `RequirePostQuantum` the default and a warning log of the negotiated group in Prefer mode were deferred by user decision.

## See Also

[[080-websocket-wss-client/plan|plan]], [[068-websocket-client/spec|068]], [[081-websocket-upgrade-auth-subprotocol/spec|081]]
