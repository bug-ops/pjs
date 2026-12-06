---
tags:
  - sdd
  - delta
created: 2026-12-06
status: draft
related:
  - "[[054-domain-services/spec|spec]]"
---

# Delta: batch-44-hardening

Issues #830. Open delta against [[054-domain-services/spec|spec]].

## MODIFIED
- Schema validation. Was: `Integer { minimum, maximum }` accepts only `JsonData::Integer`. Now: `Integer` and `Number` also accept `LargeUnsigned` and apply range checks to it.

## Deviations
none yet.
