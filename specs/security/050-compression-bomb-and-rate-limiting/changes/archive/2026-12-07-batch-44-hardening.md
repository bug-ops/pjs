---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[050-compression-bomb-and-rate-limiting/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #853. Merged on 2026-12-07 into [[050-compression-bomb-and-rate-limiting/spec|spec]].

## ADDED
- A `CompressionBombDetector` method that checks an input to be compressed against `max_decompressed_size`. `validate_pre_decompression` is unchanged.

## Deviations
none.
