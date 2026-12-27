---
applyTo: "crates/pjs-core/src/parser/**/*.rs"
---

# Parser Layer Instructions

Zero-copy and partial JSON parsing, and the aligned buffer pool. No parser uses `sonic-rs`: it only serializes streaming responses.

## Performance Requirements

- Parsing and streaming throughput is the project's core promise: no regressions
- ALWAYS benchmark before/after changes in this directory
- NEVER introduce allocations in hot paths without justification

```bash
cargo bench -p pjs-bench --bench simple_throughput -- --save-baseline before
# Make changes
cargo bench -p pjs-bench --bench simple_throughput -- --baseline before
```

See `crates/pjs-bench/README.md` for the A/B procedure. Criterion flags need an explicit `--bench <name>`.

## Zero-Copy Operations

- Use `parser::buffer_pool::{AlignedBuffer, BufferPool}` for reusable, aligned scratch buffers
- `BufferPool` enforces a total memory budget; allocations past it fail with `ResourceExhausted` after idle buffers are evicted
- Bounded memory usage prevents DoS attacks
- Depth tracking prevents stack overflow in nested JSON

## SIMD Feature Flags

- `simd-auto` - No effect; kept for compatibility (default)
- `simd-avx512` - x86_64-only. Forwards to `sonic-rs/avx512` for response serialization; requires `RUSTFLAGS="-C target-cpu=native"` to take effect

## Memory Safety

- The workspace denies `unsafe_op_in_unsafe_fn`; every `unsafe` block is explicit and carries a SAFETY comment
- 100% test coverage for any unsafe code
- Changes to `buffer_pool.rs` must pass Miri: `MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-ignore-leaks" cargo miri test -p pjson-rs --lib -- parser::buffer_pool` (the CI `miri` job)
- Bounded buffer-pool allocations to prevent DoS

## Security Requirements

- 100% test coverage for parser security checks
- Input validation for all external data
- Depth limits for nested structures
- Size limits for strings and arrays

## Hot Path Locations

Changes to these require benchmarking:

- `zero_copy.rs` - Zero-copy string handling
- `partial.rs` - Partial JSON parsing (`partial-parse`)
- `buffer_pool.rs` - Aligned buffer management
- Token iteration paths

CI also runs an instruction-count benchmark (`gungraun_parser`, Linux) that fails a pull request above +5% instructions.
