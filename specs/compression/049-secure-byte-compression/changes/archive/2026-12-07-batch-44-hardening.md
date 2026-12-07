---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[049-secure-byte-compression/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #853, #854. Merged on 2026-12-07 into [[049-secure-byte-compression/spec|spec]].

## MODIFIED
- FR-003. Was: `compress` checks input against `max_compressed_size` and returns public fields including a stored `compression_ratio`. Now: it checks input against `max_decompressed_size`; `SecureCompressedData` has private fields with `data()`, `original_size()`, `codec()` and a computed `compression_ratio()`, and only `compress` constructs it.

## REMOVED
- FR-010 `SecureDecompressionContext` and `DecompressionContextStats`.

## Deviations
none.
