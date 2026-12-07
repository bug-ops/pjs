---
aliases:
  - Buffer Pool and SIMD-aligned allocator
  - BufferPool
  - AlignedBuffer
tags:
  - sdd
  - spec
  - parser
  - memory
  - unsafe
  - simd
created: 2026-11-15
status: implemented
priority: P2
code:
  - crates/pjs-core/src/parser/buffer_pool.rs
  - crates/pjs-core/src/parser/buffer_pool/simd_aligned.rs
  - crates/pjs-bench/benches/buffer_pool.rs
  - crates/pjs-core/src/config/security.rs
related:
  - "[[038-zero-copy-lazy-json-parser/spec]]"
  - "[[041-simd-features-and-global-allocator/spec]]"
  - "[[005-string-arena-safe-interning/spec]]"
  - "[[051-security-limits-and-validated-config/spec]]"
verified: 2026-12-07
---

# Spec 040: Buffer Pool and SIMD-Aligned Allocator

Part of [[MOC-specs]]. Rules in [[constitution]]. Plan: [[040-buffer-pool-aligned-alloc/plan|plan]].

> [!info] Context
> The arena allocator (`memory::arena`, see [[005-string-arena-safe-interning/spec|005]]) was removed from the crate (CHANGELOG `[Unreleased]` / Removed). `parser::buffer_pool` (with its `SimdAligned` allocator) is what remains of the "memory" subsystem. Nothing in production code outside this module acquires pooled buffers: the only users are `examples/zero_copy_demo.rs` and `tests/zero_copy_integration_test.rs`.

## Overview

**Problem.** Parsing and framing want reusable, SIMD-aligned byte buffers with a hard memory budget, instead of repeated allocation.

**Goal.** A size-bucketed pool of aligned buffers with RAII return-to-pool, security-validated sizes, a total-memory budget, per-bucket caps, TTL cleanup, and statistics; plus a `SimdAligned` allocator (over `Global`, so the process `#[global_allocator]` still serves the memory) that backs `AlignedBuffer` as a `Vec<u8, SimdAligned>` (#790).

**Out of scope.** Choosing the global allocator ([[041-simd-features-and-global-allocator/spec|041]]); a string interner; streaming compression buffers.

## User Stories

- As a parser author, I acquire a 64-byte aligned buffer, fill it, and have it returned to the pool when dropped.
- As an operator, I cap total pooled memory and idle lifetime through the security config presets.

## Functional Requirements

### FR-040-001 and FR-040-002 Aligned allocation primitive (removed)
`AlignedAllocator`, `aligned_allocator()`, `alloc_aligned`, `realloc_aligned`, `dealloc_aligned` and `parser/aligned_alloc.rs` were removed in #790, with `tests/parser_allocator_comprehensive.rs`; `AlignedBuffer` is a safe newtype over `Vec<u8, SimdAligned>` (FR-040-014).

### FR-040-003 AlignedBuffer construction

`AlignedBuffer::new(capacity, SimdAlignment)` shall raise alignment to at least `align_of::<usize>()`; round capacity up to the alignment with checked arithmetic (overflow returns `InvalidInput`, never wraps); and use at least one alignment unit of capacity (zero capacity yields capacity == alignment). `new_sse` (16), `new_avx2` (32), `new_avx512` (64) are shorthands.
Status: done. Tests cover overflow and wraparound boundaries.

### FR-040-004 AlignedBuffer growth

`reserve(additional)` shall compute `len + additional` with checked addition, round to alignment with checked addition, reject a zero result or a result above `isize::MAX` with `InvalidInput`, and otherwise `realloc` preserving contents and alignment. `extend_from_slice` shall `reserve` as needed and copy. On a rejected `reserve` the buffer shall stay usable and unchanged.
Status: done.

### FR-040-005 Uninitialised-memory discipline

`as_slice`/`as_mut_slice` shall expose only `[0, len)`. `spare_capacity_mut()` shall expose the window `[len, capacity)` as `&mut [MaybeUninit<u8>]` (safe; it replaced `as_mut_capacity_slice`, which exposed the whole capacity). `unsafe fn set_len(new_len)` requires `new_len <= capacity` and that the first `new_len` bytes are initialised.
Status: done. Test: `test_reused_buffer_exposes_no_stale_bytes`.

### FR-040-006 Pool buckets

`BufferSize` shall have exactly five variants: `Small` = 1 KiB, `Medium` = 8 KiB, `Large` = 64 KiB, `XLarge` = 512 KiB, `Huge` = 4 MiB. `BufferSize::for_capacity(n)` shall return `Some` of Small for `0..=1024`, Medium for `..=8192`, Large for `..=65536`, XLarge for `..=524288`, Huge for `..=4194304`, and `None` for every larger value.
Status: done. `acquire_with_capacity(n)` with `n` above 4 MiB returns `DomainError::InvalidInput` instead of a smaller buffer (#747).

### FR-040-007 Acquire

`BufferPool::acquire(size)` shall: validate `size` against `buffers.max_buffer_size` (`SecurityViolation`); reuse a pooled buffer of the same size if any (cache hit, never fails on the budget); otherwise, when the live bytes (handed out plus retained) plus the size-class capacity of `size` would exceed `max_total_memory`, evict idle buffers (largest size class first, oldest first) until it fits and retry the reservation once, rejecting with `ResourceExhausted` (message contains "memory limit") only if it still does not fit; without concurrent acquires that means the checked-out bytes plus the class exceed the limit, while a racing caller may take the freed room and make the call fail safe (#773). Then allocate a new aligned buffer (cache miss). Every buffer is charged its size-class capacity (`size` rounded up to the effective alignment) from allocation until it is freed; `current_memory_usage()` returns the live bytes in O(1). A returned `PooledBuffer` shall have `len == 0`. `acquire` performs no alignment validation (#850).
Status: done.

### FR-040-008 Return on drop

`PooledBuffer` implements `Deref`/`DerefMut<Target = AlignedBuffer>`; the former `buffer`, `buffer_mut`, `capacity` and `clear` methods are reached through it (#851). When a `PooledBuffer` is dropped, the pool shall clear it and push it back to its bucket only if its capacity equals its size-class capacity, its layout alignment equals the pool's effective alignment, and the bucket holds fewer than `max_buffers_per_bucket` buffers; otherwise the buffer is freed and its charge released. A buffer grown or replaced while checked out is therefore freed; that growth is outside the budget.
Status: done. Test: `test_per_bucket_limit_enforcement`.

### FR-040-009 Cleanup

`BufferPool::cleanup()` shall free idle buffers older than `buffer_ttl` since last use, remove buckets that are empty and not accessed within the TTL, and return `CleanupStats { freed_buffers, freed_memory }`. Each freed buffer releases its charge from the live bytes. It is never invoked automatically. `cleanup()` delegates to the private `cleanup_at(now)` (a test seam). TTL boundary semantics: a buffer is freed only when its idle age is strictly greater than `buffer_ttl` (age == ttl is kept, ttl + 1 ns is freed); an empty bucket is removed when its age is at least `buffer_ttl` (age ttl - 1 ns is kept, age == ttl is removed).
Status: done.

### FR-040-010 Configuration

`PoolConfig` fields are private and always derive from a `ValidatedSecurityConfig`: `Default` (alignment 32, delegating to the validated-config conversion), `From<&ValidatedSecurityConfig>`, `from_security_config`, presets `simd_optimized()` (alignment 64, high-throughput limits), `low_memory()` (stats off), `development()`. `BufferPool::new`, `with_config`, `with_security_config` construct pools.
Status: done.

### FR-040-011 Global pool

`global_buffer_pool()` shall lazily create a process-wide pool (`OnceLock`). `initialize_global_buffer_pool(config)` shall set it once and return `DomainError::InternalError` if it was already initialised (including by an earlier `global_buffer_pool()` call).
Status: done.

### FR-040-012 Statistics

`BufferPool::stats()` returns `PoolStats` and `cleanup()` returns `CleanupStats`, both infallible (#851). When `track_stats` is true the pool shall count `total_allocations`, `cache_hits`, `cache_misses`, `cleanup_count`. `PoolStats::hit_ratio()` returns hits / allocations.
`PoolStats::current_memory_usage` and `peak_memory_usage` report the live bytes and their high-water mark regardless of `track_stats`.
Status: done (#747).

### FR-040-013 SIMD compatibility queries

`AlignedBuffer::is_aligned`, `actual_alignment`, and `is_simd_compatible(SimdType::{Sse, Avx2, Avx512, Neon})` (required alignments 16/32/64/16) shall report real pointer alignment.
Status: done.

### FR-040-014 `SimdAligned` allocator

`SimdAligned`, built by `new(SimdAlignment)`, shall be an `unsafe impl Allocator` over `Global` that serves each layout widened to `max(align, layout.align())` and re-derives the same widened layout in `deallocate`, `grow`, `grow_zeroed` and `shrink`. Every block is aligned to at least `max(align, layout.align())`; `grow` and `shrink` preserve contents up to the smaller size and keep the alignment; blocks are exactly the requested size, so `Vec::capacity` equals the capacity asked for; a zero-sized layout allocates and deallocates nothing. `AlignedBuffer` is a newtype over a private `Vec<u8, SimdAligned>` with the same public methods and the same checks as FR-040-003/004, and no manual `Send` or `Sync` impl.
Code: `parser/buffer_pool/simd_aligned.rs`. Tests: Miri unit tests for grow and shrink across alignments and for a zero-sized layout; `crates/pjs-bench/benches/buffer_pool.rs` (acquire, extend, reserve, release, 1 KiB to 1 MiB, system allocator and `mimalloc`).
Status: done (#790).

### FR-040-015 `SimdAlignment`

`SimdAlignment(NonZeroUsize)` shall be built by `TryFrom<usize>` only for a power of two <= 4096; `From<SimdType>` is the only ISA table (16/32/64/16).
Status: done (#850).

## Non-Functional Requirements

- NFR-TEST-040-002: `tests/buffer_pool_concurrency_acceptance.rs` runs 8 threads behind barriers for 50 rounds and asserts live bytes never exceed `max_total_memory`, statistics stay consistent and the full budget is available after eviction (#786).

- NFR-SEC-040-001: `pjson-rs` denies `unsafe_code` crate-wide (see [[059-crate-api-errors-features/spec|059]]); `parser::buffer_pool` opts in with `#[expect(unsafe_code, reason)]`; every `unsafe` block carries a `SAFETY` comment and `unsafe_op_in_unsafe_fn` is denied. The remaining `unsafe` is the `SimdAligned` allocator impl and `set_len`.
- NFR-SEC-040-002: size arithmetic uses checked operations (FR-040-003/004); regression tests exist for `usize::MAX` and the wraparound boundary.
- NFR-PERF-040-001: `acquire` is O(1) with a single stats lock and no thread-pool fan-out; pooled reuse avoids allocation; covered by the cache-hit counters in tests and by `crates/pjs-bench/benches/buffer_pool.rs` (a regression above 10 percent is a defect).
- NFR-CONF-040-001: default limits come from `BufferLimits::default()`: max buffer 256 MiB, total 512 MiB, TTL 300 s, 50 buffers per bucket.

## Data Model

| Type | Notes |
|---|---|
| `SimdAligned` | `align`; `Debug + Clone + Copy`; `unsafe impl Allocator` over `Global` |
| `AlignedBuffer` | `bytes: Vec<u8, SimdAligned>`, timestamps; `Send + Sync` derived, no manual impl; not `Clone` (the impl and its panic path were removed in #818, with no `try_clone` replacement) |
| `BufferPool` | `Arc<DashMap<BufferSize, BufferBucket>>`, `PoolConfig`, `Arc<parking_lot::Mutex<PoolStats>>`, `Arc<MemoryBudget>` (atomic live and peak bytes) |
| `PooledBuffer` | owns `Option<AlignedBuffer>` plus the pool handle; dereferences to `AlignedBuffer` (`Deref`/`DerefMut`) |
| `PoolConfig` | `max_buffers_per_bucket`, `max_total_memory`, `buffer_ttl`, `track_stats`, `simd_alignment`, `SecurityValidator` |
| `PoolStats`, `CleanupStats`, `SimdType`, `BufferSize` | as above |

## Edge Cases and Errors

| Case | Error |
|---|---|
| `SimdAlignment::try_from` of 0, 3, 17 or above 4096 | error |
| capacity near `usize::MAX` | `InvalidInput` ("overflows when rounding") |
| `reserve` result > `isize::MAX` | `InvalidInput` |
| allocator returns null | `ResourceExhausted` |
| `acquire` size above `max_buffer_size` | `SecurityViolation` |
| `acquire` over `max_total_memory` | idle buffers evicted first; `ResourceExhausted` ("memory limit") only if checked-out bytes leave no room |
| second `initialize_global_buffer_pool` | `InternalError` |

## Success Criteria

- `cargo nextest run -p pjson-rs` passes the buffer pool and allocator tests under both the system and `mimalloc` configurations (CI matrix).
- `cargo test --doc` passes the `spare_capacity_mut` example.

## Agent Boundaries

- Always: keep a `SAFETY:` comment on every `unsafe` block; use checked arithmetic for any size derived from a caller.
- Ask first: changing `BufferSize` discriminants (public, used as byte sizes); adding automatic background cleanup.
- Never: allocate aligned memory with raw FFI; bypass `SecurityValidator::validate_buffer_size`.

## Open Questions

- A dropped buffer is pooled without checking `max_total_memory` or its TTL; only `cleanup()` removes stale buffers, and nothing calls it.
- `AlignedBuffer::new` allocates uninitialised memory; `len` starts at 0 so reads are bounded, but `spare_capacity_mut` is the only safe way to write into the spare capacity.
- No production caller: usage is limited to `examples/zero_copy_demo.rs` and `tests/zero_copy_integration_test.rs`; the pool is covered by `benches/buffer_pool.rs`.

## See Also

- [[040-buffer-pool-aligned-alloc/plan|Plan (as built)]]
- [[041-simd-features-and-global-allocator/spec|041 SIMD features and global allocator]]
- [[051-security-limits-and-validated-config/spec|051 Security limits]] (`BufferLimits`, `ValidatedSecurityConfig`)
