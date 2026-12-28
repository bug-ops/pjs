//! GAT-based domain ports with zero-cost async abstractions
//!
//! This module provides the async domain ports. Their methods return
//! `impl Future + Send` (return-position `impl Trait` in traits), which
//! eliminates the runtime overhead of async_trait: dispatch is static and
//! the futures are never boxed.
//!
//! # Macro-Based Declarations
//!
//! Traits are declared using the `gat_port!` macro which converts ergonomic
//! async fn syntax into trait methods returning `impl Future + Send`.

use crate::domain::{
    aggregates::{CompleteRejected, DeliveryEpoch, StreamDelivery, StreamSession},
    entities::{Frame, SourceDocument, stream::StreamConfig},
    events::{DomainEvent, SessionState},
    principal::Principal,
    value_objects::{Priority, SessionId, StreamId},
};
use crate::gat_port;

// Re-export supporting types for convenience
pub use super::repositories::{
    EvictedSession, OwnerFilter, Pagination, PriorityDistribution, SessionPagination,
    SessionQueryCriteria, SessionQueryResult, SessionSortField, SortOrder, SystemTotals,
};

// ============================================================================
// Repository Ports
// ============================================================================

gat_port! {
    /// Zero-cost stream repository with GAT futures
    ///
    /// Manages session persistence with async operations.
    pub trait StreamRepositoryGat {
        /// Find session by ID
        async fn find_session(&self, session_id: SessionId) -> Option<StreamSession>;

        /// The owner of `session_id`, or `None` for an unknown session. Must not
        /// copy the session.
        async fn session_owner(&self, session_id: SessionId) -> Option<Principal>;

        /// The state of `session_id` as [`StreamSession::state`] reports it, or
        /// `None` for an unknown session. Must not copy the session.
        ///
        /// The answer is a snapshot that may be stale as soon as it is
        /// returned.
        async fn session_state(&self, session_id: SessionId) -> Option<SessionState>;

        /// The ids of the streams `session_id` holds, none for an unknown
        /// session. Must not copy the session.
        ///
        /// The answer is a snapshot that may be stale as soon as it is
        /// returned.
        async fn session_stream_ids(&self, session_id: SessionId) -> Vec<StreamId>;

        /// Apply `read` to the stored session and return what it produces, or
        /// `None` for an unknown session. Must not copy the session, so that a
        /// query costs only what `read` copies.
        ///
        /// An implementation may run `read` under a lock: it must be short,
        /// must not block and must not call back into the repository. The
        /// answer is a snapshot that may be stale as soon as it is returned.
        async fn read_session<T: Send>(
            &self,
            session_id: SessionId,
            read: impl FnOnce(&StreamSession) -> T + Send
        ) -> Option<T>;

        /// Save session (insert or update).
        ///
        /// This is a blind overwrite of the entire stored session, not a
        /// compare-and-swap — the caller is expected to hold the only
        /// reference to `session_id` for the duration of its own
        /// find-mutate-save cycle. Do not call this concurrently with any of
        /// the `*_atomic` methods (`create_stream_atomic`,
        /// `start_stream_atomic`, `cancel_stream_atomic`,
        /// `begin_stream_delivery_atomic`, `complete_stream_delivery_atomic`,
        /// `abandon_stream_delivery_atomic`, `close_session_atomic`) for the same `session_id`: those methods
        /// hold a per-session lock for their own mutation, but `save_session`
        /// does not participate in that lock, so a `save_session` call
        /// landing between one of their reads and writes can silently
        /// overwrite their update (the exact class of bug fixed in #457).
        ///
        /// A bounded implementation returns `DomainError::ResourceExhausted` for
        /// a new session, or an update that grows what a session retains, when
        /// there is no room, and `DomainError::InvalidInput` for a session that
        /// could never fit.
        async fn save_session(&self, session: StreamSession) -> ();

        /// Atomically create a stream (and apply `config`, if given) within
        /// `session_id`, returning its ID and every event currently pending
        /// on the session.
        ///
        /// Unlike a `find_session` + mutate + `save_session` cycle, implementations
        /// must apply `StreamSession::create_stream_with_config` as a single atomic
        /// read-modify-write against the stored session, so that a concurrent
        /// mutation of the *same* session (e.g. a `complete_stream_delivery_atomic`
        /// call for a different stream) cannot race and silently drop this call's
        /// update to `SessionStats` (see issue #457). The caller builds the
        /// [`SourceDocument`], so no lock is held while it is traversed, and
        /// a refused one must not be released under a lock either.
        /// The returned events are
        /// *all* events pending on the session at the moment this call drains
        /// them, not only the ones this call produced: under concurrent callers
        /// on the same session, one caller's drain can carry events another
        /// caller's mutation added moments earlier. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist,
        /// `DomainError::ResourceExhausted` if the repository has no room for a
        /// stream the session would accept (callers free room and retry on it,
        /// so a stream the session refuses must report that instead), or whatever error
        /// `StreamSession::create_stream_with_config` returns.
        async fn create_stream_atomic(
            &self,
            session_id: SessionId,
            document: SourceDocument,
            config: Option<StreamConfig>
        ) -> (StreamId, Vec<DomainEvent>);

        /// Atomically start `stream_id` within `session_id`, returning every
        /// event currently pending on the session.
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`], applying
        /// `StreamSession::start_stream` instead. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error `StreamSession::start_stream` returns.
        async fn start_stream_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId
        ) -> Vec<DomainEvent>;

        /// Atomically cancel `stream_id` within `session_id`, returning every
        /// event currently pending on the session.
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`], applying
        /// `StreamSession::cancel_stream` instead. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error `StreamSession::cancel_stream` returns.
        ///
        /// An implementation may await after committing, so a caller that
        /// needs the events must drive the future to completion.
        async fn cancel_stream_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId
        ) -> Vec<DomainEvent>;

        /// Claim the delivery of `stream_id` and prepare its frames, applying
        /// [`StreamSession::claim_delivery`] atomically and
        /// `DeliveryClaim::prepare` outside the lock. The claim is released
        /// when preparing fails, and when the future is dropped before it
        /// returns: an implementation that awaits after claiming must not
        /// leave the stream claimed until the lease expires.
        ///
        /// Returns `DomainError::SessionNotFound` if `session_id` does not
        /// exist, or whatever error those methods return.
        async fn begin_stream_delivery_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId,
            priority_threshold: Priority,
            max_frames: std::num::NonZeroUsize
        ) -> StreamDelivery;

        /// Atomically apply [`StreamSession::complete_delivery`], returning the
        /// frames and every event pending on the session.
        ///
        /// A rejection, including a session that no longer exists
        /// (`StreamNotDeliverable`), is reported inside `Ok`. An `Err` means the
        /// outcome is unknown: the caller keeps the stored frames and lets the
        /// claim expire.
        ///
        /// An implementation may await after committing, so a caller that
        /// needs the frames and events must drive the future to completion.
        async fn complete_stream_delivery_atomic(
            &self,
            session_id: SessionId,
            delivery: StreamDelivery
        ) -> Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>;

        /// Atomically apply [`StreamSession::abandon_delivery`]; succeeds for an
        /// unknown session.
        async fn abandon_stream_delivery_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId,
            epoch: DeliveryEpoch
        ) -> ();

        /// Whether `session_id` currently holds `stream_id`; `false` for an
        /// unknown session. Must not copy the session.
        ///
        /// The answer is a snapshot that may be stale as soon as it is
        /// returned; callers may use it only for best-effort cleanup.
        async fn stream_exists(&self, session_id: SessionId, stream_id: StreamId) -> bool;

        /// Atomically close `session_id`, returning every event currently
        /// pending on the session.
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`], applying
        /// `StreamSession::close` instead. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error `StreamSession::close` returns.
        ///
        /// An implementation may await after committing, so a caller that
        /// needs the events must drive the future to completion.
        async fn close_session_atomic(
            &self,
            session_id: SessionId
        ) -> Vec<DomainEvent>;

        /// Remove every session that ended at least `grace` ago and report
        /// what was removed.
        ///
        /// Implementations must decide with
        /// [`StreamSession::is_evictable`] atomically with the removal, so
        /// that a session with a delivery in flight stays. The caller deletes
        /// what other stores hold for the reported sessions.
        ///
        /// An implementation may await after removing, so a caller that needs
        /// the report must drive the future to completion.
        async fn evict_ended_sessions(
            &self,
            grace: std::time::Duration
        ) -> Vec<EvictedSession>;

        /// Sum the counters of the sessions `owner` admits, without copying
        /// them.
        ///
        /// Implementations fold every session into [`SystemTotals::add`] and
        /// set [`SystemTotals::scan_limit_reached`] when a scan bound left
        /// sessions out.
        async fn aggregate_stats(&self, owner: OwnerFilter) -> SystemTotals;

        /// Find sessions by criteria
        async fn find_sessions_by_criteria(
            &self,
            criteria: SessionQueryCriteria,
            pagination: SessionPagination
        ) -> SessionQueryResult;

        /// Check if session exists
        async fn session_exists(&self, session_id: SessionId) -> bool;
    }
}

gat_port! {
    /// Zero-cost frame store with GAT futures.
    ///
    /// Persists frames produced by the priority extractor so that
    /// `GET /pjs/sessions/{session_id}/streams/{stream_id}/frames` can return
    /// them after a `GenerateFramesCommand` has emitted them. Implementations
    /// must keep the frames append-ordered (i.e. by sequence) and bound their
    /// per-stream memory footprint.
    pub trait FrameStoreGat {
        /// Append frames produced for `stream_id`. Frames are stored in append
        /// order (which equals sequence order, since frames are emitted with
        /// monotonically increasing sequence numbers).
        ///
        /// All-or-nothing: on `Err` no frame of the call is stored.
        async fn append_frames(&self, stream_id: StreamId, frames: Vec<Frame>) -> ();

        /// Retrieve frames for `stream_id` honoring the optional filters.
        ///
        /// - `since_sequence`: only frames with `sequence > since_sequence` are returned.
        /// - `priority_filter`: only frames whose priority is `>= priority_filter` are returned.
        /// - `limit`: hard cap on returned frames (defense-in-depth against unbounded responses).
        ///
        /// Returns the filtered page plus the total number of matching frames
        /// before `limit` was applied, so callers can drive pagination.
        async fn get_frames(
            &self,
            stream_id: StreamId,
            since_sequence: Option<u64>,
            priority_filter: Option<Priority>,
            limit: Option<usize>,
        ) -> FrameStorePage;

        /// Drop every frame stored for `stream_id`.
        ///
        /// Called when a stream is removed so the store does not retain frames
        /// for streams that no longer exist.
        async fn delete_frames_for_stream(&self, stream_id: StreamId) -> ();
    }
}

/// Result of a [`FrameStoreGat::get_frames`] call.
///
/// `total_matching` reports the number of frames that satisfied the filters
/// before `limit` was applied; `frames` holds at most `limit` of them in
/// sequence order.
#[derive(Debug, Clone)]
pub struct FrameStorePage {
    /// Frames returned to the caller, in ascending sequence order.
    pub frames: Vec<Frame>,
    /// Total number of frames that matched the filters before `limit` was applied.
    pub total_matching: usize,
}

// ============================================================================
// Event Publisher Port
// ============================================================================

gat_port! {
    /// Zero-cost event publisher with GAT futures
    ///
    /// Publishes domain events for system integration.
    ///
    /// # Identity contract
    ///
    /// [`DomainEvent`] carries no identity of its own. An implementor that
    /// stores or forwards events under a unique key (e.g. as
    /// [`InMemoryEventPublisher`](crate::infrastructure::adapters::event_publisher::InMemoryEventPublisher)
    /// does with `StoredEvent`) is responsible for minting a fresh
    /// [`EventId::new`](crate::domain::events::EventId::new) at publish
    /// time. Do not derive identity from event content (e.g. hashing a
    /// `Debug` representation): structurally-identical events are
    /// indistinguishable by content and will collide.
    pub trait EventPublisherGat {
        /// Publish a single domain event
        async fn publish(&self, event: DomainEvent) -> ();

        /// Publish multiple domain events
        async fn publish_batch(&self, events: Vec<DomainEvent>) -> ();
    }
}
