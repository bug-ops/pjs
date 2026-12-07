---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[018-config-validation-startup/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #860. Merged on 2026-12-07 into [[018-config-validation-startup/spec|spec]].

## MODIFIED
- FR-001/FR-002. `PjsConfig::validate()` covers only the remaining sections; the checks of the `parser`, `streaming` and `simd` sections are removed.

## REMOVED
- `ParserConfig`, `StreamingConfig`, `SimdConfig`.

## Deviations
none.
