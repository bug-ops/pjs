//! Shared test-only mocks for domain ports.
//!
//! Holds the no-op event publisher, and consolidates the `StreamRepositoryGat` mock previously duplicated across
//! the unit test modules of `application::handlers::command_handlers`,
//! `application::handlers::query_handlers`, and `infrastructure::http::axum_adapter`
//! (#478). Not used by the `tests/` integration-test target, which is a
//! separate compilation unit with its own mocks in `tests/common/mod.rs`.

use crate::domain::{
    DomainError, DomainResult,
    aggregates::{CompleteRejected, DeliveryEpoch, StreamDelivery, StreamSession},
    entities::{Frame, SourceDocument, stream::StreamConfig},
    events::{DomainEvent, SessionState},
    ports::{
        EventPublisherGat, EvictedSession, OwnerFilter, SessionPagination, SessionQueryCriteria,
        SessionQueryResult, SessionSortField, SortOrder, StreamRepositoryGat, SystemTotals,
    },
    principal::Principal,
    value_objects::{Priority, SessionId, StreamId},
};
use std::collections::HashMap;

/// In-memory `StreamRepositoryGat` mock shared by unit tests across the crate.
///
/// Locks the whole session map per call rather than per-key like the
/// production `GatInMemoryStreamRepository`, since unit tests exercising
/// this mock don't need per-key concurrency.
pub(crate) struct MockRepository {
    sessions: parking_lot::Mutex<HashMap<SessionId, StreamSession>>,
    full_reads: std::sync::atomic::AtomicUsize,
}

impl MockRepository {
    pub(crate) fn new() -> Self {
        Self {
            sessions: parking_lot::Mutex::new(HashMap::new()),
            full_reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    pub(crate) fn add_session(&self, session: StreamSession) {
        self.sessions.lock().insert(session.id(), session);
    }

    /// How often a caller asked for a whole session.
    pub(crate) fn full_reads(&self) -> usize {
        self.full_reads.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl StreamRepositoryGat for MockRepository {
    async fn find_session(&self, session_id: SessionId) -> DomainResult<Option<StreamSession>> {
        self.full_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(self.sessions.lock().get(&session_id).cloned())
    }

    async fn session_owner(&self, session_id: SessionId) -> DomainResult<Option<Principal>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.owner().clone()))
    }

    async fn session_state(&self, session_id: SessionId) -> DomainResult<Option<SessionState>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.state().clone()))
    }

    async fn session_stream_ids(&self, session_id: SessionId) -> DomainResult<Vec<StreamId>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.streams().iter().map(|(id, _)| id).collect())
            .unwrap_or_default())
    }

    async fn read_session<T: Send>(
        &self,
        session_id: SessionId,
        read: impl FnOnce(&StreamSession) -> T + Send,
    ) -> DomainResult<Option<T>> {
        Ok(self.sessions.lock().get(&session_id).map(read))
    }

    async fn save_session(&self, session: StreamSession) -> DomainResult<()> {
        self.sessions.lock().insert(session.id(), session);
        Ok(())
    }

    async fn create_stream_atomic(
        &self,
        session_id: SessionId,
        source_data: SourceDocument,
        config: Option<StreamConfig>,
    ) -> DomainResult<(StreamId, Vec<DomainEvent>)> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        let stream_id = session.create_stream_with_config(source_data, config)?;
        Ok((stream_id, session.take_events().into_iter().collect()))
    }

    async fn start_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        session.start_stream(stream_id)?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn cancel_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        session.cancel_stream(stream_id)?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn begin_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: std::num::NonZeroUsize,
    ) -> DomainResult<StreamDelivery> {
        let claim = self
            .sessions
            .lock()
            .get_mut(&session_id)
            .ok_or_else(|| DomainError::SessionNotFound(format!("Session {session_id} not found")))?
            .claim_delivery(stream_id, std::time::Instant::now())?;
        claim.prepare(priority_threshold, max_frames)
    }

    async fn complete_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        delivery: StreamDelivery,
    ) -> DomainResult<Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>> {
        let mut sessions = self.sessions.lock();
        let Some(session) = sessions.get_mut(&session_id) else {
            return Ok(Err(CompleteRejected::StreamNotDeliverable));
        };
        Ok(session
            .complete_delivery(delivery)
            .map(|frames| (frames, session.take_events().into_iter().collect())))
    }

    async fn abandon_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        epoch: DeliveryEpoch,
    ) -> DomainResult<()> {
        if let Some(session) = self.sessions.lock().get_mut(&session_id) {
            session.abandon_delivery(stream_id, epoch);
        }
        Ok(())
    }

    async fn stream_exists(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<bool> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .is_some_and(|session| session.stream(stream_id).is_some()))
    }

    async fn close_session_atomic(&self, session_id: SessionId) -> DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        session.close()?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn evict_ended_sessions(
        &self,
        grace: std::time::Duration,
    ) -> DomainResult<Vec<EvictedSession>> {
        let now = std::time::Instant::now();
        let mut evicted = Vec::new();
        self.sessions.lock().retain(|&session_id, session| {
            if !session.is_evictable(grace, now) {
                return true;
            }
            evicted.push(EvictedSession {
                session_id,
                stream_ids: session.streams().iter().map(|(id, _)| id).collect(),
            });
            false
        });
        Ok(evicted)
    }

    async fn aggregate_stats(&self, owner: OwnerFilter) -> DomainResult<SystemTotals> {
        let criteria = SessionQueryCriteria::new(owner);
        let mut totals = SystemTotals::default();
        for session in self.sessions.lock().values() {
            if criteria.matches(session) {
                totals.add(session);
            }
        }
        Ok(totals)
    }

    async fn find_sessions_by_criteria(
        &self,
        criteria: SessionQueryCriteria,
        pagination: SessionPagination,
    ) -> DomainResult<SessionQueryResult> {
        let mut sessions: Vec<_> = self
            .sessions
            .lock()
            .values()
            .filter(|session| criteria.matches(session))
            .cloned()
            .collect();
        let total_count = sessions.len();

        if let Some(sort_field) = pagination.sort_by().copied() {
            sessions.sort_by(|a, b| {
                let cmp = match sort_field {
                    SessionSortField::CreatedAt => a.created_at().cmp(&b.created_at()),
                    SessionSortField::UpdatedAt => a.updated_at().cmp(&b.updated_at()),
                    SessionSortField::StreamCount => a.streams().len().cmp(&b.streams().len()),
                    SessionSortField::TotalBytes => {
                        a.stats().total_bytes.cmp(&b.stats().total_bytes)
                    }
                };
                match pagination.sort_order() {
                    SortOrder::Ascending => cmp,
                    SortOrder::Descending => cmp.reverse(),
                }
            });
        }

        let paginated: Vec<_> = sessions
            .into_iter()
            .skip(pagination.offset())
            .take(pagination.limit())
            .collect();
        let has_more = pagination.offset() + paginated.len() < total_count;
        Ok(SessionQueryResult {
            sessions: paginated,
            total_count,
            has_more,
            query_duration_ms: 0,
            scan_limit_reached: false,
        })
    }

    async fn session_exists(&self, session_id: SessionId) -> DomainResult<bool> {
        Ok(self.sessions.lock().contains_key(&session_id))
    }
}

/// Event publisher that discards every event.
pub(crate) struct NoopEventPublisher;

impl EventPublisherGat for NoopEventPublisher {
    async fn publish(&self, _: DomainEvent) -> DomainResult<()> {
        Ok(())
    }

    async fn publish_batch(&self, _: Vec<DomainEvent>) -> DomainResult<()> {
        Ok(())
    }
}
