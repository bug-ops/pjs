//! Shared test-only mocks for domain ports.
//!
//! Holds the no-op event publisher and stream store, and consolidates the `StreamRepositoryGat` mock previously duplicated across
//! the unit test modules of `application::handlers::command_handlers`,
//! `application::handlers::query_handlers`, and `infrastructure::http::axum_adapter`
//! (#478). Not used by the `tests/` integration-test target, which is a
//! separate compilation unit with its own mocks in `tests/common/mod.rs`.

use crate::domain::{
    DomainError, DomainResult,
    aggregates::{ClientText, StreamSession},
    entities::{Frame, Stream, stream::StreamConfig},
    events::DomainEvent,
    ports::{
        EventPublisherGat, PriorityDistribution, SessionHealthSnapshot, SessionPagination,
        SessionQueryCriteria, SessionQueryResult, SessionSortField, SortOrder, StreamFilter,
        StreamRepositoryGat, StreamStatistics, StreamStoreGat, StreamTransition,
    },
    value_objects::{JsonData, Priority, SessionId, StreamId},
};
use std::collections::HashMap;

/// Mirrors `GatInMemoryStreamRepository::matches_criteria` so mocked
/// `find_sessions_by_criteria` calls exercise real filtering semantics.
pub(crate) fn session_matches_criteria(
    session: &StreamSession,
    criteria: &SessionQueryCriteria,
) -> bool {
    if let Some(states) = criteria.states()
        && !states.contains(session.state())
    {
        return false;
    }

    if criteria.exclude_expired() && session.is_expired() {
        return false;
    }

    if let Some(after) = criteria.created_after()
        && session.created_at() < after
    {
        return false;
    }
    if let Some(before) = criteria.created_before()
        && session.created_at() > before
    {
        return false;
    }

    if let Some(has_active) = criteria.has_active_streams() {
        let has_active_streams = session.streams().values().any(|stream| stream.is_active());
        if has_active != has_active_streams {
            return false;
        }
    }

    let stream_count = session.streams().len();
    if let Some(min) = criteria.min_stream_count()
        && stream_count < min
    {
        return false;
    }
    if let Some(max) = criteria.max_stream_count()
        && stream_count > max
    {
        return false;
    }

    if let Some(pattern) = criteria.client_info_pattern() {
        match session.client().label.as_ref().map(ClientText::as_str) {
            Some(info) => {
                if !info.to_lowercase().contains(&pattern.to_lowercase()) {
                    return false;
                }
            }
            None => return false,
        }
    }

    true
}

/// In-memory `StreamRepositoryGat` mock shared by unit tests across the crate.
///
/// Locks the whole session map per call rather than per-key like the
/// production `GatInMemoryStreamRepository`, since unit tests exercising
/// this mock don't need per-key concurrency.
pub(crate) struct MockRepository {
    sessions: parking_lot::Mutex<HashMap<SessionId, StreamSession>>,
}

impl MockRepository {
    pub(crate) fn new() -> Self {
        Self {
            sessions: parking_lot::Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn add_session(&self, session: StreamSession) {
        self.sessions.lock().insert(session.id(), session);
    }
}

impl StreamRepositoryGat for MockRepository {
    async fn find_session(&self, session_id: SessionId) -> DomainResult<Option<StreamSession>> {
        Ok(self.sessions.lock().get(&session_id).cloned())
    }

    async fn save_session(&self, session: StreamSession) -> DomainResult<()> {
        self.sessions.lock().insert(session.id(), session);
        Ok(())
    }

    async fn create_stream_atomic(
        &self,
        session_id: SessionId,
        source_data: JsonData,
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

    async fn complete_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        session.complete_stream(stream_id)?;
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

    async fn generate_stream_frames_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: usize,
    ) -> DomainResult<(Vec<Frame>, Vec<DomainEvent>)> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        let frames =
            session.create_stream_patch_frames(stream_id, priority_threshold, max_frames)?;
        Ok((frames, session.take_events().into_iter().collect()))
    }

    async fn batch_generate_frames_atomic(
        &self,
        session_id: SessionId,
        priority_threshold: Priority,
        max_frames: usize,
    ) -> DomainResult<(Vec<Frame>, Vec<DomainEvent>)> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        let extracted = session.extract_prioritized_patches_for_active_streams(priority_threshold);
        let frames = session.commit_priority_frames(extracted, max_frames)?;
        Ok((frames, session.take_events().into_iter().collect()))
    }

    async fn close_session_atomic(&self, session_id: SessionId) -> DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            DomainError::SessionNotFound(format!("Session {session_id} not found"))
        })?;
        session.close()?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn remove_session(&self, session_id: SessionId) -> DomainResult<()> {
        self.sessions.lock().remove(&session_id);
        Ok(())
    }

    async fn find_active_sessions(&self) -> DomainResult<Vec<StreamSession>> {
        Ok(self.sessions.lock().values().cloned().collect())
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
            .filter(|session| session_matches_criteria(session, &criteria))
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

    async fn get_session_health(
        &self,
        session_id: SessionId,
    ) -> DomainResult<SessionHealthSnapshot> {
        Ok(SessionHealthSnapshot {
            session_id,
            is_healthy: true,
            active_streams: 0,
            total_frames: 0,
            last_activity: jiff::Timestamp::now(),
            error_rate: 0.0,
            metrics: HashMap::new(),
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

/// Stream store that holds nothing.
pub(crate) struct NoopStreamStore;

impl StreamStoreGat for NoopStreamStore {
    async fn store_stream(&self, _: Stream) -> DomainResult<()> {
        Ok(())
    }

    async fn get_stream(&self, _: StreamId) -> DomainResult<Option<Stream>> {
        Ok(None)
    }

    async fn delete_stream(&self, _: StreamId) -> DomainResult<()> {
        Ok(())
    }

    async fn list_streams_for_session(&self, _: SessionId) -> DomainResult<Vec<Stream>> {
        Ok(vec![])
    }

    async fn find_streams_by_session(
        &self,
        _: SessionId,
        _: StreamFilter,
    ) -> DomainResult<Vec<Stream>> {
        Ok(vec![])
    }

    async fn update_stream_status(&self, _: StreamId, _: StreamTransition) -> DomainResult<()> {
        Ok(())
    }

    async fn get_stream_statistics(&self, _: StreamId) -> DomainResult<StreamStatistics> {
        Ok(StreamStatistics {
            total_frames: 0,
            total_bytes: 0,
            priority_distribution: PriorityDistribution::default(),
            avg_frame_size: 0.0,
            creation_time: jiff::Timestamp::now(),
            completion_time: None,
            processing_duration: None,
        })
    }
}
