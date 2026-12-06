---
tags:
  - sdd
  - delta
created: 2026-12-06
status: merged
related:
  - "[[022-ci-js-client-enforcement/spec|spec]]"
  - "[[073-js-client-core/spec|073]]"
---

# Delta: typedoc-removed

Issues #776 and #803. Merged into [[022-ci-js-client-enforcement/spec|spec]] on 2026-12-06.

## MODIFIED
- FR-1 and FR-3: the gate in `crates/pjs-js-client` is `npm ci --ignore-scripts` followed by `npm run typecheck`, `lint`, `test` and `build`. `typedoc`, the `docs` script and the nested typedoc override are removed; `npm audit` leaves no dev `minimatch` 10 path. Overrides are `cross-spawn ^7.1.0`, `glob ^14.0.7`, `minimatch ^11.0.10`.
- `ws` moves out of `dependencies`: peer dependency `^8.23.0`, dev dependency `^8.23.1` (the cross-stack test imports it).

## Deviations
none.
