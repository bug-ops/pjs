---
tags:
  - sdd
  - plan
  - websocket
created: 2026-12-07
status: implemented
related:
  - "[[080-websocket-wss-client/spec|spec]]"
---

# Technical Plan: wss client (as built)

## Architecture

`websocket/tls.rs` builds the rustls configuration; `websocket/upgrade.rs` holds `ConnectTimeout` and `ConnectError`; `client.rs` opens TCP and runs the TLS handshake itself with `tokio_rustls::TlsConnector`, reports a classical key exchange (`tls::warn_on_classical_fallback`), then upgrades with `client_async_with_config` (#984). Dependencies: `rustls` >= 0.23.48 (`aws_lc_rs`, `prefer-post-quantum`, `std`), `rustls-native-certs`.

## Testing Strategy

`tests/batch25_wss_acceptance.rs` with `rcgen` and `tokio-rustls` (dev-dependencies).

## Contracts

| Item | Preconditions | Postconditions | Undefined behaviour |
|---|---|---|---|
| `CustomRoots::from_der` / `from_pem` | certificate bytes | at least one anchor, else `TrustRootsError` | none |
| `client_config(roots, KeyExchange)` | roots, mode | `RequirePostQuantum` restricts `kx_groups` to `X25519MLKEM768` | none |
| `connect` (`wss`) | no active connection | verified TLS 1.3 before any application byte; timeout gives `ConnectionFailed`; queued messages kept on failure | none |
