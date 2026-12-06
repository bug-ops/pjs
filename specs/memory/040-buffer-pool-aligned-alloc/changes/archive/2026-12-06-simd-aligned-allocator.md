---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[040-buffer-pool-aligned-alloc/spec|spec]]"
  - "[[078-ci-pipeline/spec|078]]"
---

# Delta: simd-aligned-allocator

Issue #790. `AlignedBuffer` stops hand-managing a raw pointer. Merged into [[040-buffer-pool-aligned-alloc/spec|spec]] on 2026-12-06.

## ADDED
- FR-040-014 `SimdAligned { align }` allocator: an `unsafe impl Allocator` over `Global` that serves each layout widened to `max(align, layout.align())` and re-derives the same widened layout in `deallocate`, `grow` and `shrink`.
- Contracts:
  - Every block is aligned to at least `max(align, layout.align())`.
  - `grow` and `shrink` preserve contents up to the smaller size and keep the alignment.
  - A zero-sized layout allocates nothing and deallocates nothing.
- Tests: Miri unit tests for grow and shrink across alignments and for a zero-sized layout; `pjs-bench/benches/buffer_pool.rs` covers acquire, extend, reserve and release from 1 KiB to 1 MiB under the system allocator and `mimalloc` (a regression above 10 percent reverts the change).

## MODIFIED
- Goal and FR-040-003..005: `AlignedBuffer` is a newtype over a private `Vec<u8, SimdAligned>` with the same public methods and the same checks (alignment 4096 cap, checked arithmetic, `isize::MAX` cap); `as_mut_capacity_slice` was replaced by the safe `spare_capacity_mut`, which exposes the window `[len, capacity)`. There is no manual `unsafe impl Send` or `Sync`.
- NFR-SEC-040-001: the remaining `unsafe` is the allocator impl; `parser::buffer_pool` opts into `unsafe` through `#[expect(unsafe_code, reason)]` (crate-level `#![deny(unsafe_code)]`, see the 059 delta).
- NFR-PERF-040-001: a dedicated benchmark now exists; resolves its `[NEEDS CLARIFICATION]`.
- Data Model: `AlignedBuffer` is a `Vec<u8, SimdAligned>` newtype with its timestamps; `AlignedAllocator` is gone.
- Spec 078 FR-016: the Miri filter is `parser::buffer_pool` only.

## REMOVED
- FR-040-001 and FR-040-002: `AlignedAllocator`, `aligned_allocator()`, `alloc_aligned`, `realloc_aligned`, `dealloc_aligned` and their exports (`parser/aligned_alloc.rs` is deleted, with `tests/parser_allocator_comprehensive.rs`); the `aligned_allocator` use in `tests/security_config_limits_acceptance.rs` is dropped.
- Frontmatter `code`: `parser/aligned_alloc.rs`, `tests/parser_allocator_comprehensive.rs`.
- Open Question "no benchmark covers the pool".

## Deviations
none.
