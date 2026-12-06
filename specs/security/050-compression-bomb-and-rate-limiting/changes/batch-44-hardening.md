---
tags:
  - sdd
  - delta
created: 2026-12-06
status: draft
related:
  - "[[050-compression-bomb-and-rate-limiting/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #853. Open delta against [[050-compression-bomb-and-rate-limiting/spec|spec]].

## ADDED
- A `CompressionBombDetector` method that checks an input to be compressed against `max_decompressed_size`. `validate_pre_decompression` is unchanged.

## Deviations
none yet.
