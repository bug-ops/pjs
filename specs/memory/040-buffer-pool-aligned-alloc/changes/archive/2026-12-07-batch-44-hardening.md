---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[040-buffer-pool-aligned-alloc/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #850, #851. Merged on 2026-12-07 into [[040-buffer-pool-aligned-alloc/spec|spec]].

## ADDED
- FR-040-015 `SimdAlignment(NonZeroUsize)`: `TryFrom<usize>` succeeds only for a power of two <= 4096; `From<SimdType>` is the only ISA table (16/32/64/16).

## MODIFIED
- FR-040-003/014. `AlignedBuffer::new(capacity, SimdAlignment)` and `SimdAligned::new(SimdAlignment)`; an invalid alignment is unrepresentable, only capacity errors remain.
- FR-040-007. `acquire` performs no alignment validation.
- FR-040-008. `PooledBuffer` implements `Deref`/`DerefMut<Target = AlignedBuffer>` (no `Option` accessors, no new `unsafe`) and has `capacity()`.
- FR-040-009/012. `stats() -> PoolStats` and `cleanup() -> CleanupStats` are infallible.
- FR-040-010. `PoolConfig::default()` delegates to `From<&ValidatedSecurityConfig>`.

## Deviations
`PooledBuffer::capacity` is reached through `Deref`.
