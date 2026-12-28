//! Common test utilities and mock implementations
//!
//! Provides reusable GAT-based mocks for testing across multiple test files

#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]
#![expect(
    dead_code,
    reason = "shared by several test binaries, each using a subset"
)]

use pjson_rs::domain::{
    DomainError, DomainResult,
    aggregates::{CompleteRejected, DeliveryEpoch, StreamDelivery, StreamSession},
    entities::{Frame, SourceDocument, Stream},
    events::{DomainEvent, SessionState},
    ports::{
        EventPublisherGat, EvictedSession, OwnerFilter, SessionPagination, SessionQueryCriteria,
        SessionQueryResult, StreamRepositoryGat, SystemTotals,
    },
    principal::Principal,
    value_objects::{Priority, SessionId, StreamId},
};
use std::collections::HashMap;
use std::num::NonZeroUsize;
#[cfg(feature = "http-server")]
use std::sync::Arc;
use std::time::Instant;

/// Completes a streaming stream the only way the aggregate offers: claim,
/// prepare and commit a delivery.
pub fn complete_stream(session: &mut StreamSession, stream_id: StreamId) -> DomainResult<()> {
    let delivery = session
        .claim_delivery(stream_id, Instant::now())?
        .prepare(Priority::BACKGROUND, NonZeroUsize::MAX)?;
    session
        .complete_delivery(delivery)
        .map(drop)
        .map_err(|rejected| DomainError::InvalidStreamState(rejected.to_string()))
}

/// Thread-safe mock repository for StreamSession entities
pub struct MockRepository {
    sessions: parking_lot::Mutex<HashMap<SessionId, StreamSession>>,
}

impl MockRepository {
    pub fn new() -> Self {
        Self {
            sessions: parking_lot::Mutex::new(HashMap::new()),
        }
    }

    pub fn with_session(session: StreamSession) -> Self {
        let mut sessions = HashMap::new();
        sessions.insert(session.id(), session);
        Self {
            sessions: parking_lot::Mutex::new(sessions),
        }
    }

    pub fn with_sessions(sessions_vec: Vec<StreamSession>) -> Self {
        let mut sessions = HashMap::new();
        for session in sessions_vec {
            sessions.insert(session.id(), session);
        }
        Self {
            sessions: parking_lot::Mutex::new(sessions),
        }
    }

    pub fn session_count(&self) -> usize {
        self.sessions.lock().len()
    }

    pub fn clear(&self) {
        self.sessions.lock().clear();
    }
}

impl StreamRepositoryGat for MockRepository {
    async fn find_session(
        &self,
        session_id: SessionId,
    ) -> pjson_rs::domain::DomainResult<Option<StreamSession>> {
        Ok(self.sessions.lock().get(&session_id).cloned())
    }

    async fn read_session<T: Send>(
        &self,
        session_id: SessionId,
        read: impl FnOnce(&StreamSession) -> T + Send,
    ) -> pjson_rs::domain::DomainResult<Option<T>> {
        Ok(self.sessions.lock().get(&session_id).map(read))
    }

    async fn save_session(&self, session: StreamSession) -> pjson_rs::domain::DomainResult<()> {
        self.sessions.lock().insert(session.id(), session);
        Ok(())
    }

    async fn create_stream_atomic(
        &self,
        session_id: SessionId,
        source_data: SourceDocument,
        config: Option<pjson_rs::domain::entities::stream::StreamConfig>,
    ) -> pjson_rs::domain::DomainResult<(StreamId, Vec<DomainEvent>)> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            pjson_rs::domain::DomainError::SessionNotFound(format!(
                "Session {session_id} not found"
            ))
        })?;
        let stream_id = session.create_stream_with_config(source_data, config)?;
        Ok((stream_id, session.take_events().into_iter().collect()))
    }

    async fn start_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> pjson_rs::domain::DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            pjson_rs::domain::DomainError::SessionNotFound(format!(
                "Session {session_id} not found"
            ))
        })?;
        session.start_stream(stream_id)?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn cancel_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> pjson_rs::domain::DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            pjson_rs::domain::DomainError::SessionNotFound(format!(
                "Session {session_id} not found"
            ))
        })?;
        session.cancel_stream(stream_id)?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn session_owner(
        &self,
        session_id: SessionId,
    ) -> pjson_rs::domain::DomainResult<Option<Principal>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.owner().clone()))
    }

    async fn session_state(
        &self,
        session_id: SessionId,
    ) -> pjson_rs::domain::DomainResult<Option<SessionState>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.state().clone()))
    }

    async fn session_stream_ids(
        &self,
        session_id: SessionId,
    ) -> pjson_rs::domain::DomainResult<Vec<StreamId>> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .map(|session| session.streams().iter().map(|(id, _)| id).collect())
            .unwrap_or_default())
    }

    async fn begin_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: std::num::NonZeroUsize,
    ) -> pjson_rs::domain::DomainResult<StreamDelivery> {
        let claim = self
            .sessions
            .lock()
            .get_mut(&session_id)
            .ok_or_else(|| {
                pjson_rs::domain::DomainError::SessionNotFound(format!(
                    "Session {session_id} not found"
                ))
            })?
            .claim_delivery(stream_id, std::time::Instant::now())?;
        claim.prepare(priority_threshold, max_frames)
    }

    async fn complete_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        delivery: StreamDelivery,
    ) -> pjson_rs::domain::DomainResult<Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>>
    {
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
    ) -> pjson_rs::domain::DomainResult<()> {
        if let Some(session) = self.sessions.lock().get_mut(&session_id) {
            session.abandon_delivery(stream_id, epoch);
        }
        Ok(())
    }

    async fn stream_exists(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> pjson_rs::domain::DomainResult<bool> {
        Ok(self
            .sessions
            .lock()
            .get(&session_id)
            .is_some_and(|session| session.stream(stream_id).is_some()))
    }

    async fn close_session_atomic(
        &self,
        session_id: SessionId,
    ) -> pjson_rs::domain::DomainResult<Vec<DomainEvent>> {
        let mut sessions = self.sessions.lock();
        let session = sessions.get_mut(&session_id).ok_or_else(|| {
            pjson_rs::domain::DomainError::SessionNotFound(format!(
                "Session {session_id} not found"
            ))
        })?;
        session.close()?;
        Ok(session.take_events().into_iter().collect())
    }

    async fn evict_ended_sessions(
        &self,
        grace: std::time::Duration,
    ) -> pjson_rs::domain::DomainResult<Vec<EvictedSession>> {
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

    async fn aggregate_stats(
        &self,
        owner: OwnerFilter,
    ) -> pjson_rs::domain::DomainResult<SystemTotals> {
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
    ) -> pjson_rs::domain::DomainResult<SessionQueryResult> {
        let sessions: Vec<_> = self
            .sessions
            .lock()
            .values()
            .filter(|session| criteria.matches(session))
            .cloned()
            .collect();
        let total_count = sessions.len();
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

    async fn session_exists(&self, session_id: SessionId) -> pjson_rs::domain::DomainResult<bool> {
        Ok(self.sessions.lock().contains_key(&session_id))
    }
}

/// Mock event publisher that tracks published events
pub struct MockEventPublisher {
    events: parking_lot::Mutex<Vec<DomainEvent>>,
}

impl MockEventPublisher {
    pub fn new() -> Self {
        Self {
            events: parking_lot::Mutex::new(Vec::new()),
        }
    }

    pub fn event_count(&self) -> usize {
        self.events.lock().len()
    }

    pub fn clear(&self) {
        self.events.lock().clear();
    }

    pub fn get_events(&self) -> Vec<DomainEvent> {
        self.events.lock().clone()
    }
}

impl EventPublisherGat for MockEventPublisher {
    async fn publish(&self, event: DomainEvent) -> pjson_rs::domain::DomainResult<()> {
        self.events.lock().push(event);
        Ok(())
    }

    async fn publish_batch(&self, events: Vec<DomainEvent>) -> pjson_rs::domain::DomainResult<()> {
        self.events.lock().extend(events);
        Ok(())
    }
}

/// Builder for creating test sessions with custom configuration
pub struct SessionBuilder {
    max_concurrent_streams: usize,
    timeout_seconds: u64,
}

impl SessionBuilder {
    pub fn new() -> Self {
        Self {
            max_concurrent_streams: 10,
            timeout_seconds: 3600,
        }
    }

    pub fn max_concurrent_streams(mut self, value: usize) -> Self {
        self.max_concurrent_streams = value;
        self
    }

    pub fn timeout_seconds(mut self, value: u64) -> Self {
        self.timeout_seconds = value;
        self
    }

    pub fn build(self) -> StreamSession {
        use pjson_rs::domain::aggregates::stream_session::{
            MaxConcurrentStreams, SessionConfig, SessionTimeout,
        };

        let config = SessionConfig {
            max_concurrent_streams: MaxConcurrentStreams::try_from(self.max_concurrent_streams)
                .expect("test stream cap in range"),
            session_timeout: SessionTimeout::try_from(self.timeout_seconds)
                .expect("test timeout in range"),
            default_stream_config: Default::default(),
            metadata: Default::default(),
        };

        let mut session = StreamSession::new(config);
        session.activate().expect("Failed to activate test session");
        session
    }
}

/// Builder for creating test streams with custom data
pub struct StreamBuilder {
    data: serde_json::Value,
    session_id: SessionId,
}

impl StreamBuilder {
    pub fn new() -> Self {
        Self {
            data: serde_json::json!({}),
            session_id: SessionId::new(),
        }
    }

    pub fn with_data(mut self, data: serde_json::Value) -> Self {
        self.data = data;
        self
    }

    pub fn with_session_id(mut self, session_id: SessionId) -> Self {
        self.session_id = session_id;
        self
    }

    pub fn build(self) -> Stream {
        use pjson_rs::domain::entities::stream::StreamConfig;
        Stream::new(self.session_id, self.data.into(), StreamConfig::default())
    }
}

/// Creates a test app state with mock dependencies
#[cfg(feature = "http-server")]
pub fn create_test_app_state()
-> pjson_rs::infrastructure::http::axum_adapter::PjsAppState<MockRepository, MockEventPublisher> {
    use pjson_rs::infrastructure::http::axum_adapter::PjsAppState;

    let repository = Arc::new(MockRepository::new());
    let event_publisher = Arc::new(MockEventPublisher::new());

    PjsAppState::new(repository, event_publisher)
}

/// Creates a test app state with pre-populated session
#[cfg(feature = "http-server")]
pub fn create_test_app_state_with_session(
    session: StreamSession,
) -> pjson_rs::infrastructure::http::axum_adapter::PjsAppState<MockRepository, MockEventPublisher> {
    use pjson_rs::infrastructure::http::axum_adapter::PjsAppState;

    let repository = Arc::new(MockRepository::with_session(session));
    let event_publisher = Arc::new(MockEventPublisher::new());

    PjsAppState::new(repository, event_publisher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_mock_repository_save_and_find() {
        let repo = MockRepository::new();
        let session = SessionBuilder::new().build();
        let session_id = session.id();

        repo.save_session(session).await.unwrap();
        let found = repo.find_session(session_id).await.unwrap();

        assert!(found.is_some());
    }

    #[tokio::test]
    async fn test_mock_event_publisher_tracks_events() {
        use pjson_rs::domain::events::DomainEvent;
        use pjson_rs::domain::value_objects::SessionId;

        let publisher = MockEventPublisher::new();
        let event = DomainEvent::SessionClosed {
            session_id: SessionId::new(),
            timestamp: jiff::Timestamp::now(),
        };

        publisher.publish(event).await.unwrap();
        assert_eq!(publisher.event_count(), 1);
    }

    #[tokio::test]
    async fn test_session_builder() {
        let session = SessionBuilder::new()
            .max_concurrent_streams(5)
            .timeout_seconds(1800)
            .build();

        assert_eq!(session.config().max_concurrent_streams.get(), 5);
        assert_eq!(u64::from(session.config().session_timeout), 1800);
    }

    #[tokio::test]
    async fn test_stream_builder() {
        let stream = StreamBuilder::new()
            .with_data(serde_json::json!({"test": "value"}))
            .build();

        assert!(!stream.id().to_string().is_empty());
    }
}
