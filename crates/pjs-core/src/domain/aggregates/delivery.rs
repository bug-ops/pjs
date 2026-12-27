//! Store-then-commit frame delivery of one stream.
//!
//! A delivery is claimed on the session ([`StreamSession::claim_delivery`]), its
//! frames are prepared on a copy of the stream ([`DeliveryClaim::prepare`]) and
//! stored by the caller, and only then committed
//! ([`StreamSession::complete_delivery`]). Until that commit the stream stays
//! `Streaming`, so a failed store leaves it retryable.
//!
//! [`StreamSession::claim_delivery`]: super::StreamSession::claim_delivery
//! [`StreamSession::complete_delivery`]: super::StreamSession::complete_delivery

use crate::domain::{
    DomainResult,
    entities::{Frame, Stream},
    value_objects::{JsonData, Priority, SessionId, StreamId},
};
use jiff::Timestamp;
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

/// Time a delivery may spend preparing and storing its frames before the caller
/// has to give it up.
pub const DELIVERY_WALL_LIMIT: Duration = Duration::from_secs(30);

/// How long a claim blocks other deliveries of its stream.
///
/// Exceeds [`DELIVERY_WALL_LIMIT`], so a delivery that honours the limit has
/// stopped writing before another one may take its stream over. A frame store
/// that blocks a thread past the lease could still write after the takeover.
/// Across a serde round-trip the lease follows the wall clock: a forward step of
/// more than 5 s can allow an early takeover, and a claim left by a crash expires
/// at most one lease after its persisted deadline.
pub const DELIVERY_LEASE: Duration = Duration::from_secs(35);

/// Identifies one claim among all claims of a session, so a delivery that lost
/// its stream can neither commit nor release the claim of its successor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeliveryEpoch(pub(super) u64);

/// The claim a session holds for one stream.
#[derive(Debug, Clone, Copy)]
pub(super) struct ClaimRecord {
    pub(super) epoch: DeliveryEpoch,
    pub(super) expires_at: Instant,
}

/// An exclusive claim whose frames are not yet prepared.
///
/// Preparing traverses the whole source document, so it is meant to run outside
/// any lock on the session.
#[derive(Debug)]
pub struct DeliveryClaim {
    pub(super) session_id: SessionId,
    pub(super) epoch: DeliveryEpoch,
    pub(super) stream: Stream,
}

impl DeliveryClaim {
    /// The claimed stream.
    pub fn stream_id(&self) -> StreamId {
        self.stream.id()
    }

    /// The epoch under which the stream is claimed.
    pub fn epoch(&self) -> DeliveryEpoch {
        self.epoch
    }

    /// The document that [`Self::prepare`] traverses.
    pub(crate) fn source_data(&self) -> Option<&JsonData> {
        self.stream.source_data()
    }

    /// Build the skeleton, at most `max_patch_frames` patch frames and the
    /// completion frame.
    ///
    /// # Errors
    ///
    /// The errors of [`Stream::plan_frames`] and [`Stream::commit_frame_plan`];
    /// the claim must then be abandoned.
    pub fn prepare(
        self,
        priority_threshold: Priority,
        max_patch_frames: NonZeroUsize,
    ) -> DomainResult<StreamDelivery> {
        let Self {
            session_id,
            epoch,
            mut stream,
        } = self;
        let base = StreamVersion::of(&stream);
        let bytes_before = stream.stats().total_bytes;
        let plan = stream.plan_frames(priority_threshold)?;
        let frames = stream.commit_frame_plan(plan, max_patch_frames)?;
        let bytes = stream.stats().total_bytes - bytes_before;
        Ok(StreamDelivery {
            session_id,
            epoch,
            base,
            bytes,
            stream,
            frames,
        })
    }
}

/// What a stream looked like when it was claimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StreamVersion {
    frames: u64,
    updated_at: Timestamp,
}

impl StreamVersion {
    pub(super) fn of(stream: &Stream) -> Self {
        Self {
            frames: stream.stats().total_frames,
            updated_at: stream.updated_at(),
        }
    }
}

/// Prepared frames waiting to be stored and committed.
#[derive(Debug)]
pub struct StreamDelivery {
    pub(super) session_id: SessionId,
    pub(super) epoch: DeliveryEpoch,
    pub(super) base: StreamVersion,
    pub(super) bytes: u64,
    /// The claimed copy with the delivery applied; replaces the stream on commit.
    pub(super) stream: Stream,
    pub(super) frames: Vec<Frame>,
}

impl StreamDelivery {
    /// The delivered stream.
    pub fn stream_id(&self) -> StreamId {
        self.stream.id()
    }

    /// The epoch under which the stream is claimed.
    pub fn epoch(&self) -> DeliveryEpoch {
        self.epoch
    }

    /// The frames to store before committing.
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }
}

/// Why a prepared delivery was not committed. Nothing was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CompleteRejected {
    /// A newer claim owns the stream and its stored frames; the caller must
    /// leave both alone.
    #[error("the delivery claim was lost to a newer delivery")]
    ClaimLost,
    /// The session or stream no longer accepts the delivery. The claim is kept:
    /// delete the stored frames, then abandon it.
    #[error("the stream can no longer be delivered")]
    StreamNotDeliverable,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::aggregates::{
        StreamSession,
        stream_session::{SessionConfig, serialize_without_owner},
    };
    use crate::domain::{DomainError, config::MAX_FINISHED_STREAMS_PER_SESSION};
    use std::assert_matches;

    fn streaming_session() -> (StreamSession, StreamId) {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let stream_id = session
            .create_stream(serde_json::json!({"a": 1}).into())
            .unwrap();
        session.start_stream(stream_id).unwrap();
        (session, stream_id)
    }

    fn deliver(claim: DeliveryClaim) -> StreamDelivery {
        claim
            .prepare(Priority::BACKGROUND, NonZeroUsize::MIN)
            .unwrap()
    }

    #[test]
    fn claim_blocks_until_its_lease_expires() {
        let (mut session, stream_id) = streaming_session();
        let now = Instant::now();
        session.claim_delivery(stream_id, now).unwrap();

        let early = session.claim_delivery(stream_id, now + DELIVERY_WALL_LIMIT);
        assert_matches!(early, Err(DomainError::ConcurrencyConflict(_)));
        session
            .claim_delivery(stream_id, now + DELIVERY_LEASE)
            .unwrap();
    }

    #[test]
    fn taken_over_delivery_can_neither_commit_nor_release_its_successor() {
        let (mut session, stream_id) = streaming_session();
        let now = Instant::now();
        let stale = deliver(session.claim_delivery(stream_id, now).unwrap());
        let later = now + DELIVERY_LEASE;
        let current = deliver(session.claim_delivery(stream_id, later).unwrap());

        session.abandon_delivery(stream_id, stale.epoch());
        assert_matches!(
            session.complete_delivery(stale),
            Err(CompleteRejected::ClaimLost)
        );
        session.complete_delivery(current).unwrap();
    }

    fn reload(session: &StreamSession) -> StreamSession {
        serde_json::from_value(serde_json::to_value(session).unwrap()).unwrap()
    }

    #[test]
    fn delivery_commits_on_a_reloaded_session_and_epochs_do_not_restart() {
        let (mut session, stream_id) = streaming_session();
        let now = Instant::now();
        let delivery = deliver(session.claim_delivery(stream_id, now).unwrap());
        let first = delivery.epoch();

        let mut reloaded = reload(&session);
        assert_matches!(
            reloaded.claim_delivery(stream_id, now),
            Err(DomainError::ConcurrencyConflict(_))
        );
        reloaded.complete_delivery(delivery).unwrap();

        let mut abandoned = reload(&session);
        abandoned.abandon_delivery(stream_id, first);
        let next = reload(&abandoned).claim_delivery(stream_id, now).unwrap();
        assert_ne!(next.epoch(), first);
    }

    #[test]
    fn delivery_of_an_evicted_stream_is_not_deliverable_after_a_reload() {
        let (mut session, stream_id) = streaming_session();
        let delivery = deliver(session.claim_delivery(stream_id, Instant::now()).unwrap());
        session.cancel_stream(stream_id).unwrap();
        for _ in 0..MAX_FINISHED_STREAMS_PER_SESSION {
            let id = session.create_stream(serde_json::json!({}).into()).unwrap();
            session.cancel_stream(id).unwrap();
        }
        assert!(session.stream(stream_id).is_none());

        assert_matches!(
            reload(&session).complete_delivery(delivery),
            Err(CompleteRejected::StreamNotDeliverable)
        );
    }

    #[test]
    fn expired_persisted_claim_can_be_taken_over() {
        let (mut session, stream_id) = streaming_session();
        session.claim_delivery(stream_id, Instant::now()).unwrap();
        let mut value = serde_json::to_value(&session).unwrap();
        value["delivery_claims"][0]["expires_at"] = "2000-01-01T00:00:00Z".into();

        let mut reloaded: StreamSession = serde_json::from_value(value).unwrap();
        reloaded.claim_delivery(stream_id, Instant::now()).unwrap();
    }

    #[test]
    fn exhausted_persisted_epoch_counter_is_rejected() {
        let (session, stream_id) = streaming_session();
        let mut value = serde_json::to_value(&session).unwrap();
        value["next_delivery_epoch"] = u64::MAX.into();

        let mut reloaded: StreamSession = serde_json::from_value(value).unwrap();

        assert_matches!(
            reloaded.claim_delivery(stream_id, Instant::now()),
            Err(DomainError::InvalidSessionState(_))
        );
    }

    #[test]
    fn inconsistent_persisted_claims_are_rejected() {
        let (mut session, stream_id) = streaming_session();
        session.claim_delivery(stream_id, Instant::now()).unwrap();
        let value = serde_json::to_value(&session).unwrap();

        let mut ahead = value.clone();
        ahead["delivery_claims"][0]["epoch"] = 2.into();
        let mut unknown = value.clone();
        unknown["delivery_claims"][0]["stream_id"] = StreamId::new().to_string().into();
        let mut duplicate = value.clone();
        let claim = duplicate["delivery_claims"][0].clone();
        duplicate["delivery_claims"] = vec![claim.clone(), claim].into();

        for invalid in [ahead, unknown, duplicate] {
            let error = serde_json::from_value::<StreamSession>(invalid).unwrap_err();
            assert!(error.to_string().contains("delivery claim"), "{error}");
        }
    }

    #[test]
    fn client_encoding_omits_the_delivery_state() {
        fn client_view<S: serde::Serializer>(
            session: &&StreamSession,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            serialize_without_owner(session, serializer)
        }
        #[derive(serde::Serialize)]
        struct Client<'a>(#[serde(serialize_with = "client_view")] &'a StreamSession);
        let (mut session, stream_id) = streaming_session();
        session.claim_delivery(stream_id, Instant::now()).unwrap();

        let value = serde_json::to_value(Client(&session)).unwrap();
        assert!(value.get("delivery_claims").is_none());
        assert!(value.get("next_delivery_epoch").is_none());
    }
}
