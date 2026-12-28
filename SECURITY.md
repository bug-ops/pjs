# Security Policy

## Supported Versions

We actively support the following versions of PJS with security updates:

| Version | Supported          | Notes                                    |
| ------- | ------------------ | ---------------------------------------- |
| 0.11.x  | :white_check_mark: | Current stable release (recommended)     |
| 0.10.x  | :x:                | Unsupported - upgrade to 0.11.x          |
| < 0.10  | :x:                | Unsupported - upgrade to 0.11.x          |

**Recommendation:** Always use the latest patch version within the supported major.minor release.

### Version Support Policy

- **Current Release**: Receives all security updates, bug fixes, and feature updates
- **Previous Patch Releases**: Security fixes backported for critical vulnerabilities (CVSS >= 7.0)
- **EOL Versions**: No security support - users must upgrade

**Rust toolchain:** `pjson-rs` builds on stable Rust 1.100 or newer (MSRV 1.100). `pjson-rs-domain` and `pjs-wasm` have an MSRV of Rust 1.89. `rust-toolchain.toml` selects stable Rust 1.101.0 for development and CI; only the Miri, fuzz and formal extraction jobs use a dated nightly, which is not a requirement for users of the crates.

## Reporting a Vulnerability

We take security seriously. If you discover a security vulnerability in PJS, please report it responsibly.

### Reporting Process

**DO NOT** create a public GitHub issue for security vulnerabilities.

**Preferred Method: GitHub Security Advisories**

1. Go to https://github.com/bug-ops/pjs/security/advisories
2. Click "Report a vulnerability"
3. Fill out the advisory form with:
   - Description of the vulnerability
   - Steps to reproduce
   - Potential impact
   - Suggested fix (if any)
   - Affected versions

**What to Include:**

1. **Description**: Clear explanation of the vulnerability
2. **Reproduction**: Step-by-step instructions to reproduce
3. **Impact**: Potential security impact (confidentiality, integrity, availability)
4. **Affected Versions**: Which versions are vulnerable
5. **Suggested Fix**: Proposed remediation (optional)
6. **Proof of Concept**: Code or steps demonstrating the issue (if applicable)
7. **Your Information**: Name and contact details (for credit and follow-up)

### Response Timeline

We are committed to responding promptly:

| Timeframe | Action |
|-----------|--------|
| **24 hours** | Initial acknowledgment of your report |
| **72 hours** | Preliminary assessment and triage (CVSS scoring) |
| **7 days** | Detailed response with timeline for fix |
| **30 days** | Security patch released (for critical vulnerabilities) |
| **60 days** | Public disclosure (coordinated with reporter) |

**Critical Vulnerabilities (CVSS >= 9.0):**
- Hotfix released within 7 days
- Immediate notification to known users
- Emergency security advisory published

**High Severity (CVSS 7.0-8.9):**
- Patch released within 30 days
- Included in next regular release or emergency patch

**Medium/Low Severity (CVSS < 7.0):**
- Fix included in next scheduled release
- Documented in CHANGELOG.md

### Coordinated Disclosure

We follow responsible disclosure practices:

1. **Private Discussion**: We work with you privately to understand and fix the issue
2. **Patch Development**: We develop and test a fix
3. **Security Advisory**: We prepare a security advisory draft
4. **Coordinated Release**: We coordinate public disclosure with you
5. **Credit**: We give you credit in the security advisory (unless you prefer to remain anonymous)

**Disclosure Timeline:**
- Default: 90 days from initial report
- Extended on request if fix is complex
- Accelerated for actively exploited vulnerabilities

## Security Update Notifications

Stay informed about security updates:

1. **GitHub Security Advisories**: https://github.com/bug-ops/pjs/security/advisories
2. **GitHub Watch**: Enable "Releases only" or "All activity" notifications
3. **Changelog**: Review `CHANGELOG.md` for security fixes
4. **Cargo Audit**: Run `cargo audit` regularly in your projects

**Subscribe to Updates:**
```bash
# Check your project's dependencies, PJS included, for advisories
cargo install cargo-audit
cargo audit
```

## Scope

### In Scope

The following are **in scope** for security vulnerability reports:

**Core Library (`pjson-rs`):**
- Memory safety violations (buffer overflows, use-after-free)
- Denial of Service (DoS) attacks
  - Decompression bombs
  - Excessive memory allocation
  - Infinite loops or excessive CPU usage
  - Stack overflow from deeply nested JSON
- Input validation bypass
- Schema validation bypass
- Integer overflow/underflow
- Unsafe code vulnerabilities

**WebAssembly (`pjs-wasm`):**
- WASM memory safety issues
- JavaScript interop vulnerabilities
- WASM-specific DoS vectors
- Security limit bypass

**HTTP/WebSocket Servers:**
- Authentication/authorization bypass
- CORS misconfiguration exploitation
- Header injection
- Request smuggling
- WebSocket protocol violations

**Security Features:**
- Rate limiting bypass
- Compression bomb protection bypass
- Depth tracking bypass
- Size limit bypass

### Out of Scope

The following are **not considered security vulnerabilities**:

- Vulnerabilities in dependencies (report to the upstream project)
- Performance issues without security impact
- Feature requests or enhancements
- Issues in demo applications (`pjs-demo`, examples)
- Third-party integrations (unless PJS code is vulnerable)
- Social engineering attacks
- Physical security
- Denial of service requiring significant resources (e.g., 1000+ servers)

**Exceptions:**
- Dependency vulnerabilities affecting PJS will be tracked and addressed
- We monitor our dependencies with `cargo-audit` and will update vulnerable dependencies

## Security Best Practices for Users

### Recommended Configuration

**Production Deployment:**

`create_pjs_router()` allows only `http://localhost:3000` and requires no authentication; it is for local development. In production, build the router from an explicit `HttpServerConfig`, add authentication, and serve it with `serve_with_limits`, which enforces connection-level limits (header read timeout, connection lifetime, connection and per-IP caps) and a graceful shutdown drain:

```rust
use std::sync::Arc;

use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::{
    ConnectionLimits, HttpServerConfig, PjsAppState, ShutdownConfig,
    auth::{ApiKeyAuthLayer, ApiKeyConfig},
    create_pjs_router_with_auth, serve_with_limits,
};
use pjson_rs::infrastructure::{GatInMemoryStreamRepository, InMemoryEventPublisher};

async fn run(alice_key: &str) -> Result<(), Box<dyn std::error::Error>> {
    let app_state = PjsAppState::new(
        Arc::new(GatInMemoryStreamRepository::new()),
        Arc::new(InMemoryEventPublisher::new()),
    );
    let config = HttpServerConfig::new(vec!["https://app.example.com".to_string()]);
    let keys = ApiKeyConfig::new([(PrincipalName::new("alice")?, alice_key)])?;
    let auth = ApiKeyAuthLayer::new(keys);
    let router = create_pjs_router_with_auth(&config, auth)?.with_state(app_state);

    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    serve_with_limits(listener, router, ConnectionLimits::default(), ShutdownConfig::default())
        .await?;
    Ok(())
}
```

`ApiKeyConfig::new` takes `(owner, key)` pairs. It rejects an empty list, an empty key, a key containing whitespace and a key configured twice. Load keys from your secret store, fail startup when one is missing, and use long random values.

The router already applies a 10 MB request body limit, a request timeout and a global concurrency cap. `ConnectionLimits::default()` closes connections after 300 seconds; a listener that serves WebSocket routes must set `max_connection_duration` to `None`.

### Session Ownership

Each HTTP session belongs to the principal that created it. Another caller gets the same 404 for it as for an unknown session, and does not see it in `/pjs/sessions`, `/pjs/sessions/search` or `/pjs/stats`.

- A principal is the authentication scheme plus an identity: the API key owner, or the issuer and subject (`iss`, `sub`) of a Bearer token. An API key owner `alice` and a token subject `alice` are different owners, and so is the subject `alice` of two different issuers.
- Several keys may share one owner, so you can rotate a key without losing its sessions.
- **Without a PJS auth layer, every caller is `Anonymous` and all callers share one trust domain:** they can read, change and close each other's sessions. This also applies when you authenticate with your own middleware or a proxy.

Two things stay global across owners:

- With the `metrics` feature, `/metrics` is public (like `/pjs/health`) and its gauges report the number of active sessions and streams of **all** owners. Restrict the path at your proxy or network if that is sensitive.
- List, search and stats queries scan at most 10,000 retained sessions in total, so one tenant's volume can make another tenant's results incomplete.

### Bearer Tokens

`JwtAuthLayer` accepts any `TokenVerifier`; the verifier returns a `TokenSubject` (an optional issuer and a subject), which owns the caller's sessions.

- The bundled verifiers require a `sub` claim and read `iss` when the token has one. An `iss` that is present but not a valid principal name rejects the token. A principal name must not contain control characters (C0 and C1), U+2028/U+2029, format characters (Unicode Cf, including the bidirectional ones) or default-ignorable code points, except ZWNJ and ZWJ, so it is safe to write to logs. The latter include the emoji selector U+FE0F, the selectors of ideographic variation sequences, the Mongolian variation selectors and the Hangul fillers. The rule applies to token `sub` and `iss`, to API key owner names and to the owner of a stored session that a custom repository reloads: a name that breaks it rejects the token, fails the key configuration or fails to decode the session.
- `MlDsaVerifier` (feature `http-auth-ml-dsa`) is the post-quantum choice for asymmetric keys.
- `JsonWebTokenVerifier` (feature `http-auth-jwt`) accepts HS256/384/512. It always refuses RS\*, PS\*, ES\* and EdDSA (`ClassicalAlgorithm`) and has no opt-in, because a cryptographically relevant quantum computer can forge those signatures. Use `MlDsaVerifier` for asymmetric keys.
- Both verifiers can select a key by the token's `kid` from a `KeySet` (at most 32 keys, one algorithm family) and replace the set at runtime through `KeyRotation`.

Residual risks when you accept tokens from more than one issuer:

- **Require `iss`.** Tokens without it cannot be told apart: the same `sub` from two issuers is then one owner, with access to the same sessions. Use `MlDsaVerifier::with_issuer`, or for `JsonWebTokenVerifier` call `Validation::set_issuer` and require the claim with `Validation::set_required_spec_claims(&["exp", "iss"])` (the call replaces the default list).
- **A `KeySet` does not bind keys to issuers.** Every key in it may assert any issuer, so issuers that do not trust each other need separate verifiers.
- A custom `TokenVerifier` must return a subject that is unique per issuer.

### Persisted Sessions

The serde form of `StreamSession` includes the in-flight delivery claims, so a custom repository that stores sessions keeps a second delivery of a stream blocked after reloading. Client-facing responses do not contain the claims.

In process, the 35-second delivery lease is monotonic. After a serde round-trip it follows the wall clock: a forward clock step of more than 5 seconds can let another delivery take the stream over early. A reloaded claim never blocks for more than 35 seconds from the moment of loading.

### WebSocket Authentication

`create_websocket_router()` does not authenticate on its own. Native clients can send an API key or Bearer header, which an auth layer checks. Browsers cannot set headers on a WebSocket, so they redeem a single-use ticket:

```rust
use std::sync::Arc;

use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::{
    RateLimitMiddleware,
    auth::{ApiKeyAuthLayer, ApiKeyConfig},
};
use pjson_rs::infrastructure::websocket::{
    AxumWebSocketTransport, WsTicketLayer, WsTicketStore, create_websocket_router,
    create_ws_ticket_router,
};
use pjson_rs::security::rate_limit::RateLimitConfig;

fn websocket_app(alice_key: &str) -> Result<axum::Router, Box<dyn std::error::Error>> {
    let keys = ApiKeyConfig::new([(PrincipalName::new("alice")?, alice_key)])?;
    let auth = ApiKeyAuthLayer::new(keys);
    let store = Arc::new(WsTicketStore::default());

    let transport = AxumWebSocketTransport::new()
        .with_allowed_origins(vec!["https://app.example.com".to_string()]);
    let upgrade = create_websocket_router()
        .layer(WsTicketLayer::with_header_auth(Arc::clone(&store), auth.clone()))
        .with_state(Arc::new(transport));
    let tickets = create_ws_ticket_router(store)
        .layer(auth)
        .layer(RateLimitMiddleware::new(RateLimitConfig::default()));

    Ok(upgrade.merge(tickets))
}
```

Serve this router with `into_make_service_with_connect_info::<SocketAddr>()`.

- **Always mount `create_ws_ticket_router` behind authentication and rate limiting.** Mounted bare, it gives a ticket to anyone. The router adds no CORS headers; add them if the page is on another origin.
- A ticket works once and expires after at most 30 seconds. By default an authenticated owner holds at most 8 unredeemed tickets (429 above that) and the store at most 1024 (503). Anonymous issuance has no per-caller quota.
- The default `WsTicketStore` keeps tickets in process memory, so several instances need sticky routing between the ticket request and the upgrade. To redeem on another instance, implement the `TicketStore` port over a shared backend; the crate ships no such adapter. The backend then holds these guarantees: consume is atomic and single-use across instances, an entry is never returned after its time-to-live, the owner is returned unchanged, the number of entries and the quota per authenticated owner are bounded, a repeated insert of one digest counts once, and operations time out. The server drops a store call after 5 seconds. The backend receives SHA-256 digests only, but whoever can write to it can mint tickets for any owner, so protect it like a session store. When a store call fails or is dropped, the request gets `503`, never a ticket or an upgrade.
- With a networked `TicketStore`, rate-limit the upgrade route as well as the ticket route: every upgrade that offers a `pjs.ticket.*` value costs one backend call before authentication. The error source an adapter returns is written to the server log, so keep credentials and connection strings out of it.
- Ticket expiry uses a monotonic clock, so a wall-clock step does not shorten or extend a ticket's life. The clock may not advance while the system is suspended.
- `WsTicketLayer::with_header_auth` serves browsers and native clients on one route; `WsTicketLayer::tickets_only` refuses native clients that send headers.

### WebSocket Client TLS

`PjsWebSocketClient` requires TLS 1.3 and a verified certificate for `wss://` and offers the hybrid post-quantum key exchange `X25519MLKEM768`. It sends credentials in clear text only to loopback hosts, unless you set `CredentialTransport::AllowPlaintext`.

The key exchange mode is set with `with_key_exchange`:

- `KeyExchange::PreferPostQuantum` (default) offers `X25519MLKEM768` first and still accepts the provider's classical groups. When the server negotiates a classical group, the client logs it at `warn` level (`tracing`).
- `KeyExchange::RequirePostQuantum` offers `X25519MLKEM768` only. A server that does not select it is refused.

```rust
use pjson_rs::infrastructure::websocket::{KeyExchange, PjsWebSocketClient};

let client = PjsWebSocketClient::new("wss://internal.example/ws")?
    .with_key_exchange(KeyExchange::RequirePostQuantum);
# Ok::<(), Box<dyn std::error::Error>>(())
```

A refusal in strict mode is a failed connection whose source is `ConnectError::TlsHandshake`, wrapping an `AlertReceived(HandshakeFailure)` alert. The alert does not say that the key exchange was the cause.

Accepted risks:

- In the default `PreferPostQuantum` mode, a server without ML-KEM support negotiates a classical key exchange. The client logs this at `warn` level as soon as the TLS handshake ends, also when the WebSocket upgrade then fails, but still sends the upgrade request with its credential, so recorded traffic is exposed to a future quantum computer. Use `RequirePostQuantum` for endpoints you control.
- Certificate signatures on the public web PKI are classical. Server authentication under `TrustRoots::Platform` is therefore quantum-forgeable in both modes. A private CA with ML-DSA certificates works through `TrustRoots::Custom`. This is a known risk the client cannot remove; it is tracked in #967.

**WASM Security Limits:**

```javascript
import { PjsParser, PriorityStream, SecurityConfig } from '@pjson/wasm';

const security = new SecurityConfig()
    .setMaxJsonSize(5 * 1024 * 1024)  // 5 MB max
    .setMaxDepth(32)                   // 32 levels max
    .setMaxArrayElements(10000)        // 10K elements max
    .setMaxObjectKeys(10000);          // 10K keys max

const parser = PjsParser.withSecurityConfig(security);

const stream = new PriorityStream();
stream.setSecurityConfig(security);
```

### Security Checklist

- [ ] **Validate Input**: Always validate JSON size before processing
- [ ] **Set Limits**: Configure appropriate depth, size, and count limits
- [ ] **Use Latest Version**: Keep PJS updated to the latest patch version
- [ ] **Audit Dependencies**: Run `cargo audit` regularly
- [ ] **Rate Limiting**: Implement rate limiting for public endpoints
- [ ] **Error Handling**: Don't expose sensitive information in error messages
- [ ] **Monitor Resources**: Track memory and CPU usage
- [ ] **Timeouts**: Set appropriate timeouts for parsing and streaming

### Built-in Security Features

PJS includes defense-in-depth security:

**Decompression Protection (v0.4.7+):**
- MAX_RLE_COUNT: 100,000 items per run-length encoded segment
- MAX_DELTA_ARRAY_SIZE: 1,000,000 elements in delta-encoded arrays
- MAX_DECOMPRESSED_SIZE: 10 MB total output (stream decompression)
- Integer overflow protection: Checked arithmetic throughout

**Parsing Limits:**
- Max JSON depth: 64 levels (configurable; in the WASM bindings this truncates deeper structure to `null` rather than rejecting the input, unlike the limits below)
- Max JSON size: 10 MB (configurable, rejected on excess)
- Max array elements: 10,000 (configurable, rejected on excess — enforced at every nesting level)
- Max object keys: 10,000 (configurable, rejected on excess — enforced at every nesting level)

**Rate Limiting:**
- Configurable per-session and global limits
- Automatic cleanup of expired sessions
- Bounded memory usage

**Connection and Memory Bounds:**
- The in-memory repository holds at most 10,000 sessions and 1 GiB of stream data by default, 256 MiB per session, and closed or expired sessions are evicted. The byte figures are estimates of stream data and frames, not a bound on process memory. The limits are shared by all callers, and rate limiting does not prevent them from being used up: a few small requests can fill the byte budget, because a stream is charged when it is created and held while its session lives. A server exposed to untrusted clients needs authentication that limits who can create sessions
- Decoding one document is limited to 128 MiB of memory, and a document whose patch frames would take more than 64 MiB besides the values is refused. The WebSocket server decodes messages above 2 KiB under a shared limit
- HTTP error responses cut the `error` text to 512 bytes, so a rejected request is not quoted back in full
- `serve_with_limits` caps connections (1024 total, 64 per source IP by default), header read time (10 s) and connection lifetime (300 s)
- The HTTP server limits the bytes held by request bodies being received or not decoded yet (256 MiB by default, `PjsAppState::with_max_request_bytes`) and by frame, session query and dictionary responses being sent (256 MiB by default, `PjsAppState::with_max_response_bytes`); a request without room is answered with `503` and `Retry-After`. Of each budget one client may hold a quarter by default, or a single larger body (`PjsAppState::with_client_budget_divisor`). The share is per peer address and does not bound what many addresses hold together. A client is the peer address (IPv6 by /64 prefix), reported by `serve_with_limits` and `into_make_service_with_connect_info::<SocketAddr>()`; under plain `axum::serve(listener, router)` there is no per-client limit. Behind a reverse proxy all clients have the proxy's address: set the divisor to 1 and limit clients at the proxy. These budgets do not cover transport buffers and do not replace authentication
- WebSocket servers enforce per-IP connection, message-rate and frame-size limits (`RateLimitConfig`) and a write timeout against peers that stop reading
- The aligned `BufferPool` enforces a total memory budget (`max_total_memory`) and fails allocations that exceed it
- The only `unsafe` code (`parser::buffer_pool`) is checked under Miri in CI

## Security Advisories

### Published Advisories

**v0.4.7 (2026-01-25) - Decompression Vulnerabilities Fixed**

Fixed 3 critical vulnerabilities in decompression algorithms:

- **VULN-001**: RLE Decompression Bomb (CVSS 7.5 → 0.0)
  - Unlimited run-length encoding could exhaust memory
  - Fixed: MAX_RLE_COUNT limit (100,000 items)

- **VULN-002**: Delta Array Size Validation (CVSS 7.5 → 0.0)
  - Delta decompression could create unbounded arrays
  - Fixed: MAX_DELTA_ARRAY_SIZE limit (1,000,000 elements)

- **VULN-003**: Integer Overflow in Delta Decompression (CVSS 7.5 → 0.0)
  - Integer overflow in cumulative delta calculation
  - Fixed: Checked arithmetic with overflow protection

**Affected Versions:** 0.3.x - 0.4.6
**Fixed In:** 0.4.7
**Mitigation:** Upgrade to 0.4.7 or later

### Past Security Issues

We maintain a history of security issues in our changelog. See `CHANGELOG.md` for details.

## Security Scanning

### Automated Scanning

Our CI pipeline includes:

- **OSV Scanner**: Vulnerability scanning on pull requests and merge groups, plus weekly on Saturdays at 17:39 UTC
- **Cargo Deny**: Advisory, license, source and ban checks (`ring` is banned: it has no post-quantum support) for the workspace and the fuzz crate
- **Clippy**: Static analysis with warnings denied
- **Miri**: Memory-safety checks of the `unsafe` buffer pool code
- **Fuzzing**: Committed seeds replayed on every relevant change; each target explored for 60 seconds weekly
- **Codecov**: Code coverage monitoring

### Manual Security Reviews

We conduct periodic security reviews:

- Code review for all PRs
- Architecture review for major changes
- Dependency audit before releases
- Penetration testing for HTTP/WebSocket features (on request)

## Responsible Disclosure Hall of Fame

We appreciate security researchers who help us keep PJS secure. Contributors who responsibly disclose vulnerabilities will be acknowledged here (with permission).

**Contributors:**
- (None yet - be the first!)

## Additional Resources

- **Rust Security Database**: https://rustsec.org/
- **OWASP Top 10**: https://owasp.org/www-project-top-ten/
- **CWE (Common Weakness Enumeration)**: https://cwe.mitre.org/
- **CVE (Common Vulnerabilities and Exposures)**: https://cve.mitre.org/

## Questions

If you have questions about this security policy, please contact:

- Email: k05h31@gmail.com
- GitHub Discussions: https://github.com/bug-ops/pjs/discussions

---

**Thank you for helping keep PJS and its users secure!**
