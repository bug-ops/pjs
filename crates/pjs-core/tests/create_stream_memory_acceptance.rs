//! Memory of the decoded documents of concurrent stream creations is bounded:
//! it does not grow with the number of requests (#995), and a document that
//! would take too much on its own is refused.
//!
//! Counts live heap bytes with its own allocator, so it cannot be built together
//! with the `mimalloc` feature, which registers another one.

#![cfg(all(feature = "http-server", not(feature = "mimalloc")))]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    num::NonZeroUsize,
    sync::atomic::{AtomicUsize, Ordering},
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use pjson_rs::infrastructure::http::axum_adapter::create_pjs_router;
use pjson_rs_domain::MAX_DESERIALIZE_BYTES;
use tokio::{sync::Mutex, task::JoinSet};
use tower::ServiceExt;

mod common;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// The counters are process-wide, so one test measures at a time.
static MEASURING: Mutex<()> = Mutex::const_new(());

struct Counting;

// SAFETY: every call is forwarded unchanged to `System`; only counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        // SAFETY: the caller upholds the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller upholds the contract of `dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// About 256 KiB of objects nested 60 deep, which decode to many times their size.
fn nested_body() -> Bytes {
    let chain = format!("{}1{}", r#"{"a":"#.repeat(60), "}".repeat(60));
    let members: Vec<_> = (0..700).map(|i| format!(r#""{i}":{chain}"#)).collect();
    format!(r#"{{"data":{{{}}}}}"#, members.join(",")).into()
}

/// A router over one session that keeps a single stream, so that what is
/// retained does not grow with the number of requests.
fn router_with_one_stream_session() -> (Router, String) {
    let session = common::SessionBuilder::new()
        .max_concurrent_streams(1)
        .build();
    let uri = format!("/pjs/sessions/{}/streams", session.id());
    let state = common::create_test_app_state_with_session(session);
    (create_pjs_router().with_state(state), uri)
}

/// About 2 MiB of arrays nested 61 deep, which would decode to over 100 times
/// their size.
fn oversized_body() -> Bytes {
    let chain = format!("{}1{}", "[".repeat(60), "]".repeat(60));
    format!(r#"{{"data":[{}]}}"#, vec![chain; 17_000].join(",")).into()
}

/// Runs `requests` at once and returns their responses with the most bytes
/// allocated on top of the starting heap.
async fn run_at_once(requests: usize, body: &Bytes) -> (Vec<Response>, usize) {
    let (app, uri) = router_with_one_stream_session();
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);

    let mut running = JoinSet::new();
    for _ in 0..requests {
        let request = Request::post(&uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.clone()))
            .unwrap();
        running.spawn(app.clone().oneshot(request));
    }
    let responses = running.join_all().await;
    let responses = responses.into_iter().map(Result::unwrap).collect();

    (
        responses,
        PEAK.load(Ordering::Relaxed).saturating_sub(baseline),
    )
}

/// Most bytes allocated on top of the starting heap while `requests` run at once.
async fn peak_of(requests: usize, body: &Bytes) -> usize {
    let (responses, peak) = run_at_once(requests, body).await;
    for response in responses {
        let status = response.status();
        assert!(status.is_success() || status.is_client_error(), "{status}");
    }
    peak
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peak_heap_does_not_grow_with_the_number_of_requests() {
    let _measuring = MEASURING.lock().await;
    let cpus = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let few = cpus.min(12);
    let many = (8 * few).min(96);
    let body = nested_body();

    let peak_few = peak_of(few, &body).await;
    let peak_many = peak_of(many, &body).await;

    // The encoded bodies wait for their turn; decoded documents do not.
    assert!(
        peak_many < 2 * peak_few + many * body.len(),
        "{few} requests: {peak_few} bytes, {many} requests: {peak_many} bytes"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn documents_above_the_memory_limit_are_refused_within_it() {
    let _measuring = MEASURING.lock().await;
    let body = oversized_body();

    let (responses, peak) = run_at_once(16, &body).await;

    for response in responses {
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let envelope: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let error = envelope["error"].as_str().unwrap();
        assert!(error.contains("bytes of memory"), "{error}");
    }
    // At most four documents are decoded at once; the rest is slack for the
    // old allocation of a growing container and for the requests themselves.
    let bound = 5 * MAX_DESERIALIZE_BYTES;
    assert!(peak < bound, "{peak} bytes, above {bound}");
}
