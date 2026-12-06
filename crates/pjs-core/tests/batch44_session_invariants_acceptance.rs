//! Aggregate-level acceptance tests for #861 (slot accounting and the finished-stream
//! retention bound, M9 finish order) and contract 5.

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::sync::Arc;

use jiff::Timestamp;
use pjson_rs::domain::{
    aggregates::{StreamSession, stream_session::SessionConfig},
    value_objects::{JsonData, StreamId},
};
use pjson_rs_domain::clock::TimeProvider;
use proptest::prelude::*;

const MAX_FINISHED: usize = 100;

struct FrozenClock(Timestamp);

impl TimeProvider for FrozenClock {
    fn now(&self) -> Timestamp {
        self.0
    }
}

fn active_session() -> StreamSession {
    let clock = Arc::new(FrozenClock(Timestamp::now()));
    let mut session = StreamSession::with_time_provider(SessionConfig::default(), clock);
    session.activate().expect("activate");
    session
}

fn finished_count(session: &StreamSession) -> usize {
    session
        .streams()
        .values()
        .filter(|stream| stream.is_finished())
        .count()
}

fn active_count(session: &StreamSession) -> u64 {
    session
        .streams()
        .values()
        .filter(|stream| stream.is_active())
        .count() as u64
}

fn finished_stream(session: &mut StreamSession) -> StreamId {
    let id = session.create_stream(JsonData::Null).expect("create");
    session.start_stream(id).expect("start");
    session.complete_stream(id).expect("complete");
    id
}

#[test]
fn test_complete_stream_beyond_retention_bound_evicts_in_finish_order() {
    let mut session = active_session();

    let ids: Vec<StreamId> = (0..150).map(|_| finished_stream(&mut session)).collect();

    assert_eq!(finished_count(&session), MAX_FINISHED);
    let (evicted, kept) = ids.split_at(50);
    assert!(evicted.iter().all(|id| session.stream(*id).is_none()));
    assert!(kept.iter().all(|id| session.stream(*id).is_some()));
}

#[test]
fn test_close_releases_every_active_slot() {
    let mut session = active_session();
    let id = session.create_stream(JsonData::Null).expect("create");
    session.start_stream(id).expect("start");

    session.close().expect("close");

    assert_eq!(session.stats().active_streams, 0);
}

#[derive(Debug, Clone)]
enum Op {
    Create,
    Start(usize),
    Complete(usize),
    Fail(usize),
    Cancel(usize),
    Close,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => Just(Op::Create),
        4 => (0..12_usize).prop_map(Op::Start),
        3 => (0..12_usize).prop_map(Op::Complete),
        2 => (0..12_usize).prop_map(Op::Fail),
        2 => (0..12_usize).prop_map(Op::Cancel),
        1 => Just(Op::Close),
    ]
}

proptest! {
    #[test]
    fn test_active_stream_counter_matches_streams_after_every_operation(
        ops in prop::collection::vec(op(), 1..60)
    ) {
        let mut session = active_session();
        let mut ids: Vec<StreamId> = Vec::new();
        // Refused operations are part of the sequence; only the invariants matter.
        let pick = |ids: &[StreamId], i: usize| ids.iter().rev().nth(i).copied();
        for op in ops {
            match op {
                Op::Create => ids.extend(session.create_stream(JsonData::Null).ok()),
                Op::Start(i) => drop(pick(&ids, i).map(|id| session.start_stream(id))),
                Op::Complete(i) => drop(pick(&ids, i).map(|id| session.complete_stream(id))),
                Op::Fail(i) => drop(pick(&ids, i).map(|id| session.fail_stream(id, "x".to_owned()))),
                Op::Cancel(i) => drop(pick(&ids, i).map(|id| session.cancel_stream(id))),
                Op::Close => drop(session.close()),
            }
            prop_assert_eq!(session.stats().active_streams, active_count(&session));
            prop_assert!(finished_count(&session) <= MAX_FINISHED);
        }
    }
}
