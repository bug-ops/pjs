# PJS Specifications

Tracked, living specifications for the PJS workspace, written in Obsidian-flavoured Markdown (open this folder as a vault, or read the files directly). Start at [MOC-specs.md](MOC-specs.md).

| Path | Content |
|------|---------|
| `MOC-specs.md` | Index of all specs with status, priority and issue |
| `constitution.md` | Non-negotiable project principles |
| `architecture-baseline.md` | Verified design-pattern inventory and drift registry |
| `testing-strategy.md` | Test layers, CI gates, regression guards |
| `decisions/` | Architecture decision records |
| `requirements/` | Reverse-engineered BRD, SRS and NFR (ISO/IEC/IEEE 29148, ISO/IEC 25010) |
| `parser/` | Parsing: SIMD backends, sonic-rs, zero-copy, partial JSON |
| `memory/` | Buffer pool, allocators, interning, regex caches |
| `domain/` | pjs-domain value objects, entities, GAT ports, aggregates, services |
| `streaming/` | Priority planning, reconstruction, stream contracts and formats |
| `compression/` | Compression algorithms, dictionaries, schema strategies |
| `security/` | Limits, bomb detection, rate limiting, validated config |
| `application/` | CQRS commands, queries, DTOs, repositories, adapters, crate API |
| `http/` | REST API, middleware, auth, negotiation, metrics, serving |
| `websocket/` | Server and client transport, wire protocol |
| `wasm-and-js-client/` | WASM bindings, packaging, TypeScript client |
| `tooling/` | Bench, fuzz, demo, CI, release, test harnesses |
| `planning/` | Roadmaps |

Spec folders keep their numeric IDs (`001-037` issue-driven, re-verified against code; `038-079` existing functionality as built, `080-081` added with batch-25, `082` added with the formal verification pilot, `spec.md` plus as-built `plan.md`) inside the area folders. Wikilinks resolve by path suffix, so `[[NNN-name/spec]]` works from any location.

Conventions: each spec carries `status` (`implemented`, `partial`, `draft`, `obsolete`), `priority`, `issue`/`pr`, `code` paths and a `verified` date; migrated specs include a Verification callout listing drift from the original. A change to an existing capability is a delta against its `spec.md`, not a new spec. Requirements tagged `Formal`/`Formal target` are to be verified with Lean (the statements of spec 082 are approved and proved in Lean about the model; the Lean model of paths, patch planning, `Set` and reconstruction is compared with the Rust code by differential tests; the statement that the Aeneas extraction of `json_tree::set` refines the model `Set` (L3) is approved and proved (#959); see [[082-protocol-core-formal-model/spec|082 Protocol core formal model]] and its [[082-protocol-core-formal-model/phase1-gate-report|Phase 1 gate report]]); its prerequisite, a deterministic patch order (FR-044-027, #920), is done. Last full verification: 2026-11-15 at HEAD dcf9b11; synced to HEAD 0cd01de (release/v0.8.0, workspace 0.8.0) on 2026-11-18 through per-PR deltas (all merged and archived under each spec's `changes/archive/`); synced again on 2026-12-06 to HEAD c2fd6d3 (issue batch #806, #807, #808 and related) through deltas archived the same way, with the cross-cutting `architecture-baseline` delta in `specs/changes/archive/`. On 2026-12-07 the batch-25 changes (HTTP ownership and delivery, WebSocket TLS and upgrade authentication, WASM and JS client) were merged and archived as deltas. For the 0.9.0 release (HEAD 96629ff, 2026-12-07) version references were updated and leftover references to removed APIs, mostly in `plan.md` files, were corrected; this was a targeted check, not a full re-verification. For the 0.10.0 release (HEAD 2b39e64, 2026-12-25) the specs were checked against every commit since v0.9.0: per-PR deltas were already archived, and remaining drift (mostly `plan.md` files, the requirements documents, the testing strategy and version references) was corrected; again not a full re-verification.
