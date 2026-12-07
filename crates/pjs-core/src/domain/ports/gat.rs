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
    aggregates::StreamSession,
    entities::{Frame, Stream, stream::StreamConfig},
    events::DomainEvent,
    value_objects::{JsonData, Priority, SessionId, StreamId},
};
use crate::gat_port;

// Re-export supporting types for convenience
pub use super::repositories::{
    Pagination, PriorityDistribution, SessionHealthSnapshot, SessionPagination,
    SessionQueryCriteria, SessionQueryResult, SessionSortField, SortOrder, StreamFilter,
    StreamStatistics, StreamTransition,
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

        /// Save session (insert or update).
        ///
        /// This is a blind overwrite of the entire stored session, not a
        /// compare-and-swap — the caller is expected to hold the only
        /// reference to `session_id` for the duration of its own
        /// find-mutate-save cycle. Do not call this concurrently with any of
        /// the `*_atomic` methods (`create_stream_atomic`,
        /// `start_stream_atomic`, `complete_stream_atomic`, `cancel_stream_atomic`,
        /// `generate_stream_frames_atomic`, `batch_generate_frames_atomic`,
        /// `close_session_atomic`) for the same `session_id`: those methods
        /// hold a per-session lock for their own mutation, but `save_session`
        /// does not participate in that lock, so a `save_session` call
        /// landing between one of their reads and writes can silently
        /// overwrite their update (the exact class of bug fixed in #457).
        async fn save_session(&self, session: StreamSession) -> ();

        /// Atomically create a stream (and apply `config`, if given) within
        /// `session_id`, returning its ID and every event currently pending
        /// on the session.
        ///
        /// Unlike a `find_session` + mutate + `save_session` cycle, implementations
        /// must apply `StreamSession::create_stream_with_config` as a single atomic
        /// read-modify-write against the stored session, so that a concurrent
        /// mutation of the *same* session (e.g. a `complete_stream_atomic` call
        /// for a different stream) cannot race and silently drop this call's
        /// update to `SessionStats` (see issue #457). The returned events are
        /// *all* events pending on the session at the moment this call drains
        /// them, not only the ones this call produced — see
        /// [`Self::complete_stream_atomic`]'s doc for why. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error `StreamSession::create_stream_with_config` returns.
        async fn create_stream_atomic(
            &self,
            session_id: SessionId,
            source_data: JsonData,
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

        /// Atomically complete `stream_id` within `session_id`, returning
        /// every event currently pending on the session.
        ///
        /// Unlike a `find_session` + mutate + `save_session` cycle, implementations
        /// must apply `StreamSession::complete_stream` as a single atomic
        /// read-modify-write against the stored session, so that concurrent
        /// completions for the *same* session cannot race and silently drop
        /// one call's update to `SessionStats` (see issue #457). The returned
        /// `Vec<DomainEvent>` is *all* events pending on the session at the
        /// moment this call drains them (mirroring `save_and_publish`'s
        /// existing save-then-drain behavior for the generic command path),
        /// not only the `StreamCompleted` event this specific call produced —
        /// under concurrent callers on the same session, one caller's drain
        /// can carry events another caller's mutation added moments earlier.
        /// Returns `DomainError::SessionNotFound` if `session_id` does not
        /// exist, or whatever error `StreamSession::complete_stream` returns
        /// (e.g. the stream does not exist or is not in a completable state).
        async fn complete_stream_atomic(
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
        async fn cancel_stream_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId
        ) -> Vec<DomainEvent>;

        /// Atomically deliver `stream_id` within `session_id`: skeleton,
        /// patch frames and completion frame, leaving the stream completed.
        /// Returns the frames and every event currently pending on the
        /// session.
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`], applying
        /// `StreamSession::plan_stream_frames` and
        /// `StreamSession::commit_stream_frames`. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error those methods return.
        async fn generate_stream_frames_atomic(
            &self,
            session_id: SessionId,
            stream_id: StreamId,
            priority_threshold: Priority,
            max_frames: std::num::NonZeroUsize
        ) -> (Vec<Frame>, Vec<DomainEvent>);

        /// Whether `session_id` currently holds `stream_id`; `false` for an
        /// unknown session. Must not copy the session.
        ///
        /// The answer is a snapshot that may be stale as soon as it is
        /// returned; callers may use it only for best-effort cleanup.
        async fn stream_exists(&self, session_id: SessionId, stream_id: StreamId) -> bool;

        /// Atomically generate priority frames across every `Streaming`
        /// stream in `session_id`, returning the frames and every event
        /// currently pending on the session.
        ///
        /// `priority_threshold` is an inclusive minimum (`>=`): a patch is
        /// emitted only if its computed [`Priority`] is greater than or
        /// equal to it (e.g. `Priority::BACKGROUND`, the lowest defined
        /// value, admits every patch).
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`] for the
        /// read-modify-write as a whole, but implementations should mirror
        /// [`Self::generate_stream_frames_atomic`]'s extract-then-commit
        /// split (via `StreamSession::extract_prioritized_patches_for_active_streams`
        /// and `StreamSession::commit_priority_frames`) rather than holding
        /// the lock for the full per-stream traversal: this method iterates
        /// every `Streaming` stream in the session, so the CPU cost of a
        /// naive single-phase implementation scales with stream count, not
        /// just payload size. A stream that transitions out of `Streaming`
        /// between extraction and commit is skipped rather than failing the
        /// whole batch. Returns `DomainError::SessionNotFound` if
        /// `session_id` does not exist, or whatever error
        /// `StreamSession::commit_priority_frames` returns.
        async fn batch_generate_frames_atomic(
            &self,
            session_id: SessionId,
            priority_threshold: Priority,
            max_frames: usize
        ) -> (Vec<Frame>, Vec<DomainEvent>);

        /// Atomically close `session_id`, returning every event currently
        /// pending on the session.
        ///
        /// Same atomicity contract as [`Self::create_stream_atomic`], applying
        /// `StreamSession::close` instead. Returns
        /// `DomainError::SessionNotFound` if `session_id` does not exist, or
        /// whatever error `StreamSession::close` returns.
        async fn close_session_atomic(
            &self,
            session_id: SessionId
        ) -> Vec<DomainEvent>;

        /// Remove session
        async fn remove_session(&self, session_id: SessionId) -> ();

        /// Find all active sessions
        async fn find_active_sessions(&self) -> Vec<StreamSession>;

        /// Find sessions by criteria
        async fn find_sessions_by_criteria(
            &self,
            criteria: SessionQueryCriteria,
            pagination: SessionPagination
        ) -> SessionQueryResult;

        /// Get session health snapshot
        async fn get_session_health(&self, session_id: SessionId) -> SessionHealthSnapshot;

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

gat_port! {
    /// Zero-cost stream store with GAT futures
    ///
    /// Provides stream-level storage operations.
    pub trait StreamStoreGat {
        /// Store a stream
        async fn store_stream(&self, stream: Stream) -> ();

        /// Retrieve stream by ID
        async fn get_stream(&self, stream_id: StreamId) -> Option<Stream>;

        /// Delete stream
        async fn delete_stream(&self, stream_id: StreamId) -> ();

        /// List streams for session
        async fn list_streams_for_session(&self, session_id: SessionId) -> Vec<Stream>;

        /// Find streams by session with filter
        async fn find_streams_by_session(&self, session_id: SessionId, filter: StreamFilter) -> Vec<Stream>;

        /// Apply a lifecycle transition to a stream
        ///
        /// Returns `StreamNotFound` for an unknown id and
        /// `InvalidStateTransition` when the stream's current state forbids it.
        async fn update_stream_status(&self, stream_id: StreamId, transition: StreamTransition) -> ();

        /// Get stream statistics
        async fn get_stream_statistics(&self, stream_id: StreamId) -> StreamStatistics;
    }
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
