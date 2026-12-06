//! Acceptance tests for #786 (item 5): concurrent `BufferPool::acquire` calls that
//! each trigger idle-buffer eviction keep the memory budget exact.

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::sync::Barrier;
use std::thread;

use pjson_rs::config::{SecurityConfig, Validate};
use pjson_rs::parser::{BufferPool, BufferSize, PooledBuffer};

const LARGE: usize = BufferSize::Large as usize;
const XLARGE: usize = BufferSize::XLarge as usize;
const BUDGET: usize = 4 * XLARGE;
const THREADS: usize = 8;
const ROUNDS: usize = 50;

fn pool() -> BufferPool {
    let mut config = SecurityConfig::default();
    config.buffers.max_total_memory = BUDGET;
    config.buffers.max_buffer_size = BUDGET;
    config.buffers.buffer_ttl_secs = 300;
    config.sessions.max_session_data_size = BUDGET;
    BufferPool::with_security_config(config.validated().expect("consistent config"))
}

fn fill_with_idle_xlarge(pool: &BufferPool) {
    let held: Vec<PooledBuffer> = (0..4)
        .map(|_| pool.acquire(BufferSize::XLarge).expect("within budget"))
        .collect();
    drop(held);
}

#[test]
fn concurrent_acquires_that_evict_never_exceed_the_budget() {
    for round in 0..ROUNDS {
        let pool = pool();
        fill_with_idle_xlarge(&pool);
        assert_eq!(pool.current_memory_usage(), BUDGET, "round {round}");

        let start = Barrier::new(THREADS);
        let all_acquired = Barrier::new(THREADS);
        thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    start.wait();
                    let buffer = pool
                        .acquire(BufferSize::Large)
                        .expect("idle buffers cover the shortfall");
                    all_acquired.wait();
                    let live = pool.current_memory_usage();
                    assert!(live <= BUDGET, "round {round}: live {live} > {BUDGET}");
                    assert!(live >= THREADS * LARGE, "round {round}: live {live}");
                    drop(buffer);
                });
            }
        });

        let live = pool.current_memory_usage();
        let stats = pool.stats().expect("stats readable");
        assert!(live <= BUDGET, "round {round}: live {live} > {BUDGET}");
        assert_eq!(stats.current_memory_usage, live, "round {round}");
        assert!(stats.peak_memory_usage <= BUDGET, "round {round}");
        assert!(stats.peak_memory_usage >= live, "round {round}");
    }
}

#[test]
fn full_budget_is_available_again_after_concurrent_eviction() {
    let pool = pool();
    fill_with_idle_xlarge(&pool);
    let start = Barrier::new(THREADS);
    thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                start.wait();
                drop(pool.acquire(BufferSize::Large).expect("evicts idle"));
            });
        }
    });

    let held: Vec<PooledBuffer> = (0..4)
        .map(|_| {
            pool.acquire(BufferSize::XLarge)
                .expect("idle Large buffers are evicted for a full XLarge budget")
        })
        .collect();

    assert_eq!(pool.current_memory_usage(), BUDGET);
    drop(held);
}
