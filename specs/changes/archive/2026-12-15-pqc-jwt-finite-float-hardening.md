---
tags:
  - sdd
  - delta
created: 2026-12-15
status: merged
related:
  - "[[007-http-auth-middleware/spec|007]]"
  - "[[019-jsondata-nan-handling/spec|019]]"
  - "[[039-partial-json-jiter-parser/spec|039]]"
  - "[[042-domain-crate-contract-and-value-objects/spec|042]]"
  - "[[053-stream-session-aggregate/spec|053]]"
  - "[[054-domain-services/spec|054]]"
  - "[[078-ci-pipeline/spec|078]]"
  - "[[080-websocket-wss-client/spec|080]]"
  - "[[081-websocket-upgrade-auth-subprotocol/spec|081]]"
  - "[[082-protocol-core-formal-model/spec|082]]"
---

# Delta: pqc-jwt-finite-float-hardening

Issues #903, #907, #904, #909, #960, #961, #958, #948, #906, #949. Merged on 2026-12-15 into the specs listed above; no status changes.

## MODIFIED
- 007 FR-003, FR-007. Was: classical JWT algorithms behind `AlgorithmPolicy::AllowClassical`. Now: always refused (`ClassicalAlgorithm`); `AlgorithmPolicy`, `new_with_policy`, `with_rotating_keys_and_policy` removed (#903).
- 053 `PrincipalName`. Was: no ASCII control characters. Now: no Cc, U+2028/2029 or bidi formatting characters, all as `ControlCharacter` (#907).
- 019, 042 (FR-042-007, -009, -010). Was: `Float(f64)`, canonical-bit Eq/Hash, `Display` `1` for `1.0`. Now: `Float(FiniteF64)`, `NonFiniteFloat`, derived Eq, `Display` equals `Serialize` (#960, #961).
- 054 FR-002. Was: validation rejects NaN/inf. Now: unrepresentable, branch removed.
- 039 FR-039-003, `JiterConfig`. Was: `allow_inf_nan`. Now: field removed; out-of-range number is `Truncated` at input end, `NumberOutOfRange` otherwise.
- 080. Was: prefer-only key exchange, open strict mode. Now: FR-004 `KeyExchange::{PreferPostQuantum, RequirePostQuantum}`, FR-005 ML-DSA chains (#904).
- 081. Was: expiry on the wall clock, `with_clock`. Now: monotonic `Instant`; `with_clock` removed (#909).
- 078. Was: `feature-matrix` with `--no-dev-deps` and `CARGO_BUILD_WARNINGS=warn`. Now: neither (#906).
- 082. Was: `sorry_count` over every `.lean` file; `allow-sorry` request line. Now: reachable modules only (#948); `allow-sorry` removed (#958).

## Deviations
- #958 and #948 are fixed in this repo before the plugin port (#954 must carry both).
