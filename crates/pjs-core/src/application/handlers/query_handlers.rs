//! Query handlers for read operations

use crate::{
    application::{
        ApplicationError, ApplicationResult,
        dto::{SessionSummary, StreamSummary},
        handlers::QueryHandlerGat,
        queries::*,
    },
    domain::{
        SessionState,
        aggregates::StreamSession,
        ports::{
            FrameStoreGat, OwnerFilter, SessionPagination, SessionQueryCriteria,
            SessionQueryResult, StreamRepositoryGat,
        },
        value_objects::SessionId,
    },
};
use std::{sync::Arc, time::Instant};

use crate::domain::config::MAX_FRAMES_PAGE_SIZE;

/// What `read` takes from the stored session, or [`ApplicationError::NotFound`].
async fn read_session<R: StreamRepositoryGat, T: Send>(
    repository: &R,
    session_id: SessionId,
    read: impl FnOnce(&StreamSession) -> T + Send,
) -> ApplicationResult<T> {
    repository
        .read_session(session_id, read)
        .await
        .map_err(ApplicationError::Domain)?
        .ok_or_else(|| ApplicationError::session_not_found(session_id))
}

fn sessions_response(page: SessionQueryResult) -> SessionsResponse {
    SessionsResponse {
        sessions: page.sessions.iter().map(SessionSummary::from).collect(),
        total_count: page.total_count,
        has_more: page.has_more,
    }
}

/// Handler for session-related queries
#[derive(Debug)]
pub struct SessionQueryHandler<R>
where
    R: StreamRepositoryGat + 'static,
{
    repository: Arc<R>,
}

impl<R> SessionQueryHandler<R>
where
    R: StreamRepositoryGat + 'static,
{
    /// Construct a handler that reads sessions from `repository`.
    pub fn new(repository: Arc<R>) -> Self {
        Self { repository }
    }
}

impl<R> QueryHandlerGat<AuthorizeSessionAccessQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, query: AuthorizeSessionAccessQuery) -> ApplicationResult<()> {
        let owner = self
            .repository
            .session_owner(query.session_id.into())
            .await
            .map_err(ApplicationError::Domain)?;
        if owner.as_ref() == Some(&query.principal) {
            Ok(())
        } else {
            Err(ApplicationError::session_not_found(query.session_id))
        }
    }
}

impl<R> QueryHandlerGat<GetSessionQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = SessionResponse;

    async fn handle(&self, query: GetSessionQuery) -> ApplicationResult<Self::Response> {
        read_session(&*self.repository, query.session_id.into(), |session| {
            SessionResponse {
                session: SessionSummary::from(session),
                stream_ids: session.streams().iter().map(|(id, _)| id.into()).collect(),
            }
        })
        .await
    }
}

impl<R> QueryHandlerGat<GetActiveSessionsQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = SessionsResponse;

    async fn handle(&self, query: GetActiveSessionsQuery) -> ApplicationResult<Self::Response> {
        const MAX_PAGE_SIZE: usize = 100;
        let limit = query.limit.unwrap_or(MAX_PAGE_SIZE).min(MAX_PAGE_SIZE);
        let offset = query.offset.unwrap_or(0);

        let pagination = SessionPagination::new(offset, limit)?;

        let result = self
            .repository
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Only(query.owner)),
                pagination,
            )
            .await
            .map_err(ApplicationError::Domain)?;

        Ok(sessions_response(result))
    }
}

impl<R> QueryHandlerGat<GetSessionHealthQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = HealthResponse;

    async fn handle(&self, query: GetSessionHealthQuery) -> ApplicationResult<Self::Response> {
        let health = read_session(
            &*self.repository,
            query.session_id.into(),
            StreamSession::health_check,
        )
        .await?;

        Ok(HealthResponse { health })
    }
}

impl<R> QueryHandlerGat<SearchSessionsQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = SessionsResponse;

    async fn handle(&self, query: SearchSessionsQuery) -> ApplicationResult<Self::Response> {
        const MAX_PAGE_SIZE: usize = 100;
        let limit = query.limit.unwrap_or(MAX_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE);
        let offset = query
            .offset
            .unwrap_or(0)
            .min(crate::domain::config::MAX_PAGINATION_OFFSET);

        // With no explicit state filter, default to active-only (state ==
        // Active and not expired). An explicit `filters.state` opts out of that
        // default and matches only the requested state(s), expired or not.
        let (state, exclude_expired) = match query.filters.state {
            Some(state) => (state, false),
            None => (SessionState::Active, true),
        };

        let mut criteria = SessionQueryCriteria::builder(OwnerFilter::Only(query.owner))
            .exclude_expired(exclude_expired)
            .states(vec![state]);
        if let Some(after) = query.filters.created_after {
            criteria = criteria.created_after(after);
        }
        if let Some(before) = query.filters.created_before {
            criteria = criteria.created_before(before);
        }
        if let Some(pattern) = query.filters.client_info {
            criteria = criteria.client_info_pattern(pattern);
        }
        if let Some(active) = query.filters.has_active_streams {
            criteria = criteria.has_active_streams(active);
        }
        let criteria = criteria.build()?;

        let sort_by = query.sort_by;
        let sort_order = query.sort_order.unwrap_or(SortOrder::Ascending);

        let mut pagination = SessionPagination::new(offset, limit)?;
        if let Some(sort_by) = sort_by {
            pagination = pagination.with_sort(sort_by, sort_order);
        }

        let result = self
            .repository
            .find_sessions_by_criteria(criteria, pagination)
            .await
            .map_err(ApplicationError::Domain)?;

        Ok(sessions_response(result))
    }
}

impl<R> QueryHandlerGat<GetSessionStatsQuery> for SessionQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = SessionStatsResponse;

    async fn handle(&self, query: GetSessionStatsQuery) -> ApplicationResult<Self::Response> {
        read_session(&*self.repository, query.session_id.into(), |session| {
            let streams = session.streams();
            SessionStatsResponse {
                session_id: session.id().into(),
                stats: session.stats().clone(),
                stream_count: streams.len(),
                active_stream_count: streams.values().filter(|s| s.is_active()).count(),
                created_at: session.created_at(),
                updated_at: session.updated_at(),
                duration_ms: session
                    .duration()
                    .and_then(|d| i64::try_from(d.as_millis()).ok()),
            }
        })
        .await
    }
}

/// Handler for stream-related queries
#[derive(Debug)]
pub struct StreamQueryHandler<R, F>
where
    R: StreamRepositoryGat + 'static,
    F: FrameStoreGat + 'static,
{
    session_repository: Arc<R>,
    frame_store: Arc<F>,
}

impl<R, F> StreamQueryHandler<R, F>
where
    R: StreamRepositoryGat + 'static,
    F: FrameStoreGat + 'static,
{
    /// Construct a system-level query handler from the supplied dependencies.
    pub fn new(session_repository: Arc<R>, frame_store: Arc<F>) -> Self {
        Self {
            session_repository,
            frame_store,
        }
    }
}

impl<R, F> QueryHandlerGat<GetStreamQuery> for StreamQueryHandler<R, F>
where
    R: StreamRepositoryGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = StreamResponse;

    async fn handle(&self, query: GetStreamQuery) -> ApplicationResult<Self::Response> {
        let stream_id = query.stream_id.into();
        let stream = read_session(
            &*self.session_repository,
            query.session_id.into(),
            |session| session.stream(stream_id).map(StreamSummary::from),
        )
        .await?
        .ok_or_else(|| ApplicationError::stream_not_found(query.stream_id))?;

        Ok(StreamResponse { stream })
    }
}

impl<R, F> QueryHandlerGat<GetStreamFramesQuery> for StreamQueryHandler<R, F>
where
    R: StreamRepositoryGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = FramesResponse;

    async fn handle(&self, query: GetStreamFramesQuery) -> ApplicationResult<Self::Response> {
        // Validate the stream exists without copying the session.
        if !self
            .session_repository
            .stream_exists(query.session_id.into(), query.stream_id.into())
            .await
            .map_err(ApplicationError::Domain)?
        {
            let session_exists = self
                .session_repository
                .session_exists(query.session_id.into())
                .await
                .map_err(ApplicationError::Domain)?;
            return Err(if session_exists {
                ApplicationError::stream_not_found(query.stream_id)
            } else {
                ApplicationError::session_not_found(query.session_id)
            });
        }

        // Cap requested page size to MAX_FRAMES_PAGE_SIZE so a client cannot
        // ask for an unbounded response. Honor None as "give me everything
        // up to the cap".
        let limit = Some(
            query
                .limit
                .map(|l| l.min(MAX_FRAMES_PAGE_SIZE))
                .unwrap_or(MAX_FRAMES_PAGE_SIZE),
        );
        let priority_filter = query
            .priority_filter
            .map(crate::domain::value_objects::Priority::try_from)
            .transpose()
            .map_err(ApplicationError::Domain)?;

        let page = self
            .frame_store
            .get_frames(
                query.stream_id.into(),
                query.since_sequence,
                priority_filter,
                limit,
            )
            .await
            .map_err(ApplicationError::Domain)?;

        Ok(FramesResponse {
            frames: page.frames,
            total_count: page.total_matching,
        })
    }
}

/// Handler for system statistics
#[derive(Debug)]
pub struct SystemQueryHandler<R>
where
    R: StreamRepositoryGat + 'static,
{
    repository: Arc<R>,
    started_at: Instant,
}

impl<R> SystemQueryHandler<R>
where
    R: StreamRepositoryGat + 'static,
{
    /// Create a new handler, recording `Instant::now()` as the startup time.
    pub fn new(repository: Arc<R>) -> Self {
        Self {
            repository,
            started_at: Instant::now(),
        }
    }

    /// Create a handler with an explicit startup instant.
    ///
    /// Useful when multiple handlers share a single process-start time.
    ///
    /// # Examples
    ///
    /// ```ignore
    /// let started_at = std::time::Instant::now();
    /// let handler = SystemQueryHandler::with_start_time(repo, started_at);
    /// ```
    pub fn with_start_time(repository: Arc<R>, started_at: Instant) -> Self {
        Self {
            repository,
            started_at,
        }
    }
}

impl<R> QueryHandlerGat<GetSystemStatsQuery> for SystemQueryHandler<R>
where
    R: StreamRepositoryGat + Send + Sync,
{
    type Response = SystemStatsResponse;

    async fn handle(&self, query: GetSystemStatsQuery) -> ApplicationResult<Self::Response> {
        let owner = match query.scope {
            StatsScope::All => OwnerFilter::Any,
            StatsScope::OwnedBy(principal) => OwnerFilter::Only(principal),
        };
        let totals = self
            .repository
            .aggregate_stats(owner)
            .await
            .map_err(ApplicationError::Domain)?;

        let average_session_duration_seconds = if totals.completed_sessions > 0 {
            totals.completed_duration.as_secs_f64() / totals.completed_sessions as f64
        } else {
            0.0
        };

        // Floor to 1 to avoid divide-by-zero when the query runs immediately on startup.
        let uptime_seconds = self.started_at.elapsed().as_secs().max(1);
        let frames_per_second = totals.frames as f64 / uptime_seconds as f64;
        let bytes_per_second = totals.bytes as f64 / uptime_seconds as f64;

        Ok(SystemStatsResponse {
            total_sessions: totals.sessions,
            active_sessions: totals.active_sessions,
            total_streams: totals.streams,
            active_streams: totals.active_streams,
            total_frames: totals.frames,
            total_bytes: totals.bytes,
            scan_limit_reached: totals.scan_limit_reached,
            average_session_duration_seconds,
            frames_per_second,
            bytes_per_second,
            uptime_seconds,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        aggregates::{ClientInfo, StreamSession, stream_session::SessionConfig},
        entities::Frame,
        ports::TimeProvider,
        value_objects::{JsonData, Priority, SessionId},
    };
    use crate::test_support::MockRepository;
    use core::assert_matches;
    use jiff::Timestamp;

    #[tokio::test]
    async fn test_get_session_query() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        // Create and add a session
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        repository.add_session(session);

        // Query the session
        let query = GetSessionQuery {
            session_id: session_id.into(),
        };
        let result = handler.handle(query).await;

        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.session.id, session_id.into());
    }

    #[tokio::test]
    async fn test_get_session_not_found() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetSessionQuery {
            session_id: SessionId::new().into(),
        };
        let result = handler.handle(query).await;

        assert!(result.is_err());
        match result.err().unwrap() {
            ApplicationError::NotFound(_) => {}
            _ => panic!("Expected NotFound error"),
        }
    }

    #[tokio::test]
    async fn test_get_active_sessions_query() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        // Add multiple sessions
        for i in 0..5 {
            let mut session = StreamSession::new(SessionConfig::default());
            if i < 3 {
                let _ = session.activate();
            }
            repository.add_session(session);
        }

        // Query active sessions
        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            offset: None,
            limit: None,
        };
        let result = handler.handle(query).await;

        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 5);
        assert_eq!(response.total_count, 5);
    }

    #[tokio::test]
    async fn test_get_active_sessions_with_pagination() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        // Add 10 sessions
        for _ in 0..10 {
            let mut session = StreamSession::new(SessionConfig::default());
            let _ = session.activate();
            repository.add_session(session);
        }

        // Query with pagination
        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            offset: Some(3),
            limit: Some(4),
        };
        let result = handler.handle(query).await;

        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 4);
        assert_eq!(response.total_count, 10);
        assert!(response.has_more);
    }

    #[tokio::test]
    async fn test_get_active_sessions_last_page_has_more_false() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        for _ in 0..5 {
            let mut session = StreamSession::new(SessionConfig::default());
            let _ = session.activate();
            repository.add_session(session);
        }

        // offset=3, limit=4 → only 2 remain → last page
        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            offset: Some(3),
            limit: Some(4),
        };
        let response = handler.handle(query).await.unwrap();
        assert_eq!(response.sessions.len(), 2);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_get_active_sessions_page_cap() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        for _ in 0..110 {
            let mut session = StreamSession::new(SessionConfig::default());
            let _ = session.activate();
            repository.add_session(session);
        }

        // limit=200 must be capped to 100
        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            offset: Some(0),
            limit: Some(200),
        };
        let response = handler.handle(query).await.unwrap();
        assert!(response.sessions.len() <= 100);
        assert!(response.has_more);
    }

    #[tokio::test]
    async fn test_get_session_health_query() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        // Create and add a session
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        repository.add_session(session);

        // Query session health
        let query = GetSessionHealthQuery {
            session_id: session_id.into(),
        };
        let result = handler.handle(query).await;

        assert!(result.is_ok());
        let response = result.unwrap();
        assert!(response.health.is_healthy);
    }

    #[tokio::test]
    async fn reads_of_one_session_do_not_copy_it() {
        let repository = Arc::new(MockRepository::new());
        let mut session = make_session(None);
        let session_id = session.id().into();
        let stream_id = session
            .create_stream(crate::domain::value_objects::JsonData::Null)
            .unwrap()
            .into();
        repository.add_session(session);
        let sessions = SessionQueryHandler::new(repository.clone());
        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let streams = StreamQueryHandler::new(repository.clone(), frame_store);

        let got = sessions
            .handle(GetSessionQuery { session_id })
            .await
            .unwrap();
        assert_eq!(got.stream_ids, vec![stream_id]);
        sessions
            .handle(GetSessionHealthQuery { session_id })
            .await
            .unwrap();
        let stats = sessions
            .handle(GetSessionStatsQuery { session_id })
            .await
            .unwrap();
        assert_eq!((stats.stream_count, stats.active_stream_count), (1, 1));
        let query = GetStreamQuery {
            session_id,
            stream_id,
        };
        let got: StreamResponse = QueryHandlerGat::handle(&streams, query).await.unwrap();
        assert_eq!(got.stream.id, stream_id);

        assert_eq!(repository.full_reads(), 0);
    }

    #[tokio::test]
    async fn get_stream_tells_an_unknown_stream_from_an_unknown_session() {
        use crate::domain::value_objects::StreamId;

        let repository = Arc::new(MockRepository::new());
        let session = make_session(None);
        let known = session.id();
        repository.add_session(session);
        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(repository, frame_store);

        for (session_id, expected) in [(known, "Stream "), (SessionId::new(), "Session ")] {
            let query = GetStreamQuery {
                session_id: session_id.into(),
                stream_id: StreamId::new().into(),
            };
            let result: ApplicationResult<StreamResponse> =
                QueryHandlerGat::handle(&handler, query).await;
            assert_matches!(result, Err(ApplicationError::NotFound(m)) if m.starts_with(expected));
        }
    }

    #[tokio::test]
    async fn test_session_handler_creation() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository.clone());

        // Test that handlers can be created successfully
        assert!(std::ptr::eq(
            handler.repository.as_ref(),
            repository.as_ref()
        ));
    }

    #[tokio::test]
    async fn test_stream_handler_creation() {
        let session_repository = Arc::new(MockRepository::new());
        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(session_repository.clone(), frame_store);

        // Test that handlers can be created successfully
        assert!(std::ptr::eq(
            handler.session_repository.as_ref(),
            session_repository.as_ref()
        ));
    }

    #[tokio::test]
    async fn test_system_handler_creation() {
        let repository = Arc::new(MockRepository::new());
        let handler = SystemQueryHandler::new(repository.clone());

        // Test that handlers can be created successfully
        assert!(std::ptr::eq(
            handler.repository.as_ref(),
            repository.as_ref()
        ));
    }

    #[tokio::test]
    async fn test_system_handler_real_uptime() {
        use std::time::{Duration, Instant};

        let repository = Arc::new(MockRepository::new());
        // Simulate a handler that started 10 seconds ago.
        let started_at = Instant::now() - Duration::from_secs(10);
        let handler = SystemQueryHandler::with_start_time(repository, started_at);

        let query = GetSystemStatsQuery {
            scope: crate::application::queries::StatsScope::All,
        };
        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();

        assert!(
            result.uptime_seconds >= 10,
            "uptime_seconds should be at least 10, got {}",
            result.uptime_seconds
        );
    }

    struct SteppedClock(parking_lot::Mutex<Timestamp>);

    impl TimeProvider for SteppedClock {
        fn now(&self) -> Timestamp {
            *self.0.lock()
        }
    }

    /// A session that delivered one stream of `data` and, when `lifetime` is
    /// given, was closed that many seconds after it was created.
    fn delivered_session(data: JsonData, lifetime: Option<i64>) -> (StreamSession, Vec<Frame>) {
        let start = Timestamp::now();
        let clock = Arc::new(SteppedClock(parking_lot::Mutex::new(start)));
        let mut session =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        session.activate().unwrap();
        let stream_id = session.create_stream(data).unwrap();
        session.start_stream(stream_id).unwrap();
        let delivery = session
            .claim_delivery(stream_id, std::time::Instant::now())
            .unwrap()
            .prepare(Priority::BACKGROUND, std::num::NonZeroUsize::MIN)
            .unwrap();
        let frames = session.complete_delivery(delivery).unwrap();
        if let Some(seconds) = lifetime {
            *clock.0.lock() = start + jiff::SignedDuration::from_secs(seconds);
            session.close().unwrap();
        }
        (session, frames)
    }

    #[tokio::test]
    async fn test_system_stats_sum_traffic_and_completed_lifetimes() {
        use std::time::{Duration, Instant};

        let repository = Arc::new(MockRepository::new());
        let mut frames = Vec::new();
        for (data, lifetime) in [
            (serde_json::json!({"a": 1}), Some(40)),
            (serde_json::json!({"b": "text", "c": 2}), Some(20)),
            (serde_json::json!({"d": true}), None),
        ] {
            let (session, delivered) = delivered_session(data.into(), lifetime);
            repository.add_session(session);
            frames.extend(delivered);
        }
        let total_frames = frames.len() as u64;
        let total_bytes: u64 = frames.iter().map(|f| f.estimated_size() as u64).sum();
        let started_at = Instant::now()
            .checked_sub(Duration::from_secs(100))
            .unwrap();
        let handler = SystemQueryHandler::with_start_time(repository, started_at);

        let stats = QueryHandlerGat::handle(
            &handler,
            GetSystemStatsQuery {
                scope: crate::application::queries::StatsScope::All,
            },
        )
        .await
        .unwrap();

        let uptime = stats.uptime_seconds as f64;
        assert!(stats.uptime_seconds >= 100);
        assert_eq!(stats.total_frames, total_frames);
        assert_eq!(stats.total_bytes, total_bytes);
        assert_eq!(stats.frames_per_second, total_frames as f64 / uptime);
        assert_eq!(stats.bytes_per_second, total_bytes as f64 / uptime);
        // The open session has no lifetime to average yet.
        assert_eq!(stats.average_session_duration_seconds, 30.0);
    }

    #[tokio::test]
    async fn test_get_stream_frames_session_not_found() {
        use crate::domain::value_objects::{SessionId, StreamId};

        let session_repository = Arc::new(MockRepository::new());
        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(session_repository, frame_store);

        let query = GetStreamFramesQuery {
            session_id: SessionId::new().into(),
            stream_id: StreamId::new().into(),
            since_sequence: None,
            priority_filter: None,
            limit: None,
        };

        let result: ApplicationResult<FramesResponse> =
            QueryHandlerGat::handle(&handler, query).await;
        assert_matches!(result, Err(ApplicationError::NotFound(m)) if m.starts_with("Session "));
    }

    #[tokio::test]
    async fn test_get_stream_frames_stream_not_found() {
        use crate::domain::value_objects::StreamId;

        let session_repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        session_repository.add_session(session);

        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(session_repository, frame_store);

        let query = GetStreamFramesQuery {
            session_id: session_id.into(),
            stream_id: StreamId::new().into(),
            since_sequence: None,
            priority_filter: None,
            limit: None,
        };

        let result: ApplicationResult<FramesResponse> =
            QueryHandlerGat::handle(&handler, query).await;
        assert_matches!(result, Err(ApplicationError::NotFound(m)) if m.starts_with("Stream "));
    }

    #[tokio::test]
    async fn test_get_stream_frames_returns_empty() {
        use crate::domain::value_objects::JsonData;

        let session_repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        let stream_id = session
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        session_repository.add_session(session);

        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(session_repository, frame_store);

        let query = GetStreamFramesQuery {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            since_sequence: None,
            priority_filter: None,
            limit: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();
        assert_eq!(result.frames.len(), 0);
        assert_eq!(result.total_count, 0);
    }

    #[tokio::test]
    async fn test_get_stream_frames_returns_persisted_frames() {
        use crate::domain::{
            entities::frame::FramePatch,
            ports::FrameStoreGat,
            value_objects::{JsonData, JsonPath, Priority},
        };
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let session_repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        let stream_id = session
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        session_repository.add_session(session);

        let frame_store = Arc::new(InMemoryFrameStore::new());

        // Simulate the command handler having appended frames.
        let frames = (1..=3)
            .map(|seq| {
                let patch = FramePatch::set(
                    JsonPath::new(format!("$.field_{seq}")).unwrap(),
                    JsonData::Integer(seq as i64),
                );
                crate::domain::entities::Frame::patch(stream_id, seq, Priority::HIGH, vec![patch])
                    .unwrap()
            })
            .collect();
        frame_store.append_frames(stream_id, frames).await.unwrap();

        let handler = StreamQueryHandler::new(session_repository, frame_store);

        let query = GetStreamFramesQuery {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            since_sequence: None,
            priority_filter: None,
            limit: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();
        assert_eq!(result.frames.len(), 3);
        assert_eq!(result.total_count, 3);
        assert_eq!(
            result
                .frames
                .iter()
                .map(crate::domain::entities::Frame::sequence)
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[tokio::test]
    async fn test_get_stream_frames_applies_filters() {
        use crate::domain::{
            entities::frame::FramePatch,
            ports::FrameStoreGat,
            value_objects::{JsonData, JsonPath, Priority},
        };
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let session_repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        let stream_id = session
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        session_repository.add_session(session);

        let frame_store = Arc::new(InMemoryFrameStore::new());

        // Three frames with mixed priorities and sequences.
        let frames: Vec<_> = [
            (1u64, Priority::LOW),
            (2, Priority::HIGH),
            (3, Priority::CRITICAL),
        ]
        .into_iter()
        .map(|(seq, prio)| {
            let patch = FramePatch::set(
                JsonPath::new(format!("$.field_{seq}")).unwrap(),
                JsonData::Integer(seq as i64),
            );
            crate::domain::entities::Frame::patch(stream_id, seq, prio, vec![patch]).unwrap()
        })
        .collect();
        frame_store.append_frames(stream_id, frames).await.unwrap();

        let handler = StreamQueryHandler::new(session_repository, frame_store);

        // since_sequence=1 + priority>=HIGH should leave seq 2 and 3.
        let query = GetStreamFramesQuery {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            since_sequence: Some(1),
            priority_filter: Some(Priority::HIGH.into()),
            limit: Some(10),
        };

        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();
        assert_eq!(result.frames.len(), 2);
        assert_eq!(result.total_count, 2);
        assert_eq!(
            result
                .frames
                .iter()
                .map(crate::domain::entities::Frame::sequence)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[tokio::test]
    async fn test_get_stream_frames_caps_limit_to_max() {
        use crate::domain::{
            entities::frame::FramePatch,
            ports::FrameStoreGat,
            value_objects::{JsonData, JsonPath, Priority},
        };
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let session_repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        let stream_id = session
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        session_repository.add_session(session);

        let frame_store = Arc::new(InMemoryFrameStore::new());
        let frames: Vec<_> = (1..=5)
            .map(|seq| {
                let patch = FramePatch::set(
                    JsonPath::new(format!("$.field_{seq}")).unwrap(),
                    JsonData::Integer(seq as i64),
                );
                crate::domain::entities::Frame::patch(stream_id, seq, Priority::HIGH, vec![patch])
                    .unwrap()
            })
            .collect();
        frame_store.append_frames(stream_id, frames).await.unwrap();

        let handler = StreamQueryHandler::new(session_repository, frame_store);

        // limit=999_999 must be capped to MAX_FRAMES_PAGE_SIZE without erroring.
        let query = GetStreamFramesQuery {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            since_sequence: None,
            priority_filter: None,
            limit: Some(999_999),
        };

        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();
        assert_eq!(result.frames.len(), 5);
        assert_eq!(result.total_count, 5);
    }

    #[tokio::test]
    async fn test_get_session_stats_not_found() {
        use crate::domain::value_objects::SessionId;

        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetSessionStatsQuery {
            session_id: SessionId::new().into(),
        };

        let result: ApplicationResult<SessionStatsResponse> =
            QueryHandlerGat::handle(&handler, query).await;
        assert_matches!(result, Err(ApplicationError::NotFound(_)));
    }

    #[tokio::test]
    async fn test_get_session_stats_returns_metadata() {
        use crate::domain::value_objects::JsonData;

        let repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        let session_id = session.id();
        let created_at = session.created_at();
        // Add two streams so we can assert stream_count.
        let _ = session.create_stream(JsonData::from(serde_json::json!({"a": 1})));
        let _ = session.create_stream(JsonData::from(serde_json::json!({"b": 2})));
        repository.add_session(session);

        let handler = SessionQueryHandler::new(repository);

        let query = GetSessionStatsQuery {
            session_id: session_id.into(),
        };

        let result = QueryHandlerGat::handle(&handler, query).await.unwrap();
        assert_eq!(result.stream_count, 2);
        assert_eq!(result.created_at, created_at);
    }

    // ===== Additional Query Handler Tests for CQ-003 (Coverage Improvement) =====

    #[tokio::test]
    async fn test_get_active_sessions_empty() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            limit: Some(10),
            offset: Some(0),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 0);
        assert_eq!(response.total_count, 0);
    }

    #[tokio::test]
    async fn test_get_active_sessions_with_limit() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            limit: Some(5),
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_get_active_sessions_with_offset() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            limit: None,
            offset: Some(10),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_get_active_sessions_offset_beyond_count() {
        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetActiveSessionsQuery {
            owner: Default::default(),
            limit: Some(10),
            offset: Some(1000),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 0);
    }

    #[tokio::test]
    async fn test_get_stream_not_found() {
        use crate::domain::value_objects::{SessionId, StreamId};

        let session_repository = Arc::new(MockRepository::new());
        let frame_store = Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new());
        let handler = StreamQueryHandler::new(session_repository, frame_store);

        let query = GetStreamQuery {
            session_id: SessionId::new().into(),
            stream_id: StreamId::new().into(),
        };

        let result: ApplicationResult<StreamResponse> =
            QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_session_query_not_found() {
        use crate::domain::value_objects::SessionId;

        let repository = Arc::new(MockRepository::new());
        let handler = SessionQueryHandler::new(repository);

        let query = GetSessionQuery {
            session_id: SessionId::new().into(),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_err());
    }

    // Helper to build an active session with optional client_info
    fn make_session(client_info: Option<&str>) -> StreamSession {
        let mut session = StreamSession::new(SessionConfig::default());
        let _ = session.activate();
        if let Some(info) = client_info {
            session.set_client(ClientInfo {
                label: Some(info.into()),
                ..ClientInfo::default()
            });
        }
        session
    }

    #[tokio::test]
    async fn test_client_info_filter_matching_passes() {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(make_session(Some("Mozilla/5.0 (compatible; TestBot/1.0)")));
        let handler = SessionQueryHandler::new(repository);

        // Use mixed-case filter to verify case-insensitive matching.
        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                client_info: Some("testbot".to_owned()),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_client_info_filter_non_matching_rejected() {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(make_session(Some("Mozilla/5.0 (compatible; TestBot/1.0)")));
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                client_info: Some("OtherClient".to_owned()),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 0);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_client_info_filter_no_info_rejected() {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(make_session(None));
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                client_info: Some("TestBot".to_owned()),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 0);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_client_info_filter_none_passes_all() {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(make_session(Some("SomeAgent/2.0")));
        repository.add_session(make_session(None));
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 2);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_client_info_filter_case_insensitive() {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(make_session(Some("Mozilla/5.0 (compatible; TESTBOT/2.0)")));
        let handler = SessionQueryHandler::new(repository);

        // Filter uses lowercase while session value is uppercase — must still match.
        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                client_info: Some("testbot".to_owned()),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_search_sessions_with_pagination_has_more_true() {
        let repository = Arc::new(MockRepository::new());
        for _ in 0..10 {
            repository.add_session(make_session(None));
        }
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: Some(4),
            offset: Some(3),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 4);
        assert_eq!(response.total_count, 10);
        assert!(response.has_more);
    }

    #[tokio::test]
    async fn test_search_sessions_last_page_has_more_false() {
        let repository = Arc::new(MockRepository::new());
        for _ in 0..7 {
            repository.add_session(make_session(None));
        }
        let handler = SessionQueryHandler::new(repository);

        // offset=3, limit=4 → page of 4 exactly reaches total_count=7 → full last page
        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: Some(4),
            offset: Some(3),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 4);
        assert_eq!(response.total_count, 7);
        assert!(!response.has_more);
    }

    #[tokio::test]
    async fn test_search_sessions_filter_and_pagination_combined() {
        let repository = Arc::new(MockRepository::new());
        // 8 sessions matching the "active" state filter.
        for _ in 0..8 {
            repository.add_session(make_session(None));
        }
        // 3 sessions in a non-matching state (never activated).
        for _ in 0..3 {
            repository.add_session(StreamSession::new(SessionConfig::default()));
        }
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                state: Some(SessionState::Active),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: Some(3),
            offset: Some(2),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 3);
        assert_eq!(response.total_count, 8);
        assert!(response.has_more);
    }

    #[tokio::test]
    async fn test_search_sessions_max_page_size_clamped() {
        let repository = Arc::new(MockRepository::new());
        for _ in 0..150 {
            repository.add_session(make_session(None));
        }
        let handler = SessionQueryHandler::new(repository);

        // Requested limit exceeds MAX_PAGE_SIZE (100); the handler must clamp it.
        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: Some(500),
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 100);
        assert_eq!(response.total_count, 150);
        assert!(response.has_more);
    }

    #[tokio::test]
    async fn test_search_sessions_sort_by_stream_count_descending() {
        use crate::domain::value_objects::JsonData;

        let repository = Arc::new(MockRepository::new());

        let mut few = make_session(None);
        few.create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        let few_id = few.id();

        let mut many = make_session(None);
        for _ in 0..3 {
            many.create_stream(JsonData::from(serde_json::json!({"k": "v"})))
                .unwrap();
        }
        let many_id = many.id();

        let none = make_session(None);
        let none_id = none.id();

        repository.add_session(few);
        repository.add_session(many);
        repository.add_session(none);
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: Some(SessionSortField::StreamCount),
            sort_order: Some(SortOrder::Descending),
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        let ids: Vec<_> = response
            .sessions
            .iter()
            .map(|s| SessionId::from(s.id))
            .collect();
        assert_eq!(ids, vec![many_id, few_id, none_id]);
    }

    #[tokio::test]
    async fn test_search_sessions_sort_by_total_bytes_descending() {
        use crate::domain::value_objects::{JsonData, Priority};

        let repository = Arc::new(MockRepository::new());

        // Session with a real byte-carrying patch frame batch.
        let mut heavy = make_session(None);
        let heavy_stream = heavy
            .create_stream(JsonData::String(
                "hello world payload, quite a few bytes here".to_owned(),
            ))
            .unwrap();
        heavy.start_stream(heavy_stream).unwrap();
        let delivery = heavy
            .claim_delivery(heavy_stream, Instant::now())
            .unwrap()
            .prepare(Priority::LOW, std::num::NonZeroUsize::new(100).unwrap())
            .unwrap();
        heavy.complete_delivery(delivery).unwrap();
        let heavy_id = heavy.id();

        // Session with no streams, so total_bytes stays zero.
        let empty = make_session(None);
        let empty_id = empty.id();

        assert!(heavy.stats().total_bytes > empty.stats().total_bytes);

        repository.add_session(heavy);
        repository.add_session(empty);
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: Some(SessionSortField::TotalBytes),
            sort_order: Some(SortOrder::Descending),
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        let ids: Vec<_> = response
            .sessions
            .iter()
            .map(|s| SessionId::from(s.id))
            .collect();
        assert_eq!(ids, vec![heavy_id, empty_id]);
    }

    /// Deterministic clock letting tests control `created_at`/`updated_at`
    /// ordering without relying on wall-clock sleeps. Each call to `now()`
    /// advances the clock so successive sessions/mutations get distinct,
    /// strictly increasing timestamps.
    struct FixedTimeProvider {
        counter: std::sync::atomic::AtomicI64,
    }

    impl FixedTimeProvider {
        fn new() -> Self {
            Self {
                counter: std::sync::atomic::AtomicI64::new(0),
            }
        }
    }

    impl TimeProvider for FixedTimeProvider {
        fn now(&self) -> jiff::Timestamp {
            let offset = self
                .counter
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Timestamp::now() + jiff::SignedDuration::from_secs(offset)
        }
    }

    #[tokio::test]
    async fn test_search_sessions_sort_by_created_at_descending() {
        let clock = std::sync::Arc::new(FixedTimeProvider::new());
        let repository = Arc::new(MockRepository::new());

        let mut first = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        first.activate().unwrap();
        let first_id = first.id();

        let mut second = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        second.activate().unwrap();
        let second_id = second.id();

        repository.add_session(first);
        repository.add_session(second);
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: Some(SessionSortField::CreatedAt),
            sort_order: Some(SortOrder::Descending),
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        let ids: Vec<_> = response
            .sessions
            .iter()
            .map(|s| SessionId::from(s.id))
            .collect();
        assert_eq!(ids, vec![second_id, first_id]);
    }

    #[tokio::test]
    async fn test_search_sessions_sort_by_updated_at_descending() {
        use crate::domain::value_objects::JsonData;

        let clock = std::sync::Arc::new(FixedTimeProvider::new());
        let repository = Arc::new(MockRepository::new());

        // Both sessions created back-to-back; only `touched`'s later mutation
        // advances its `updated_at` past `untouched`'s.
        let mut untouched =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        untouched.activate().unwrap();
        let untouched_id = untouched.id();

        let mut touched =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        touched.activate().unwrap();
        touched
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        let touched_id = touched.id();

        assert!(touched.updated_at() > untouched.updated_at());

        repository.add_session(untouched);
        repository.add_session(touched);
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: Some(SessionSortField::UpdatedAt),
            sort_order: Some(SortOrder::Descending),
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        let ids: Vec<_> = response
            .sessions
            .iter()
            .map(|s| SessionId::from(s.id))
            .collect();
        assert_eq!(ids, vec![touched_id, untouched_id]);
    }

    #[tokio::test]
    async fn test_search_sessions_created_after_before_filter() {
        let clock = std::sync::Arc::new(FixedTimeProvider::new());
        let repository = Arc::new(MockRepository::new());

        // Three sessions created at strictly increasing timestamps (t=0,1,2).
        let mut early = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        early.activate().unwrap();

        let mut middle = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        middle.activate().unwrap();
        let middle_id = middle.id();
        let middle_created_at = middle.created_at();

        let mut late = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        late.activate().unwrap();

        repository.add_session(early);
        repository.add_session(middle);
        repository.add_session(late);
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                created_after: Some(middle_created_at - jiff::SignedDuration::from_millis(1)),
                created_before: Some(middle_created_at + jiff::SignedDuration::from_millis(1)),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert_eq!(response.sessions[0].id, middle_id.into());
    }

    #[tokio::test]
    async fn test_search_sessions_has_active_streams_filter() {
        use crate::domain::value_objects::JsonData;

        let repository = Arc::new(MockRepository::new());

        let mut with_active = make_session(None);
        let stream_id = with_active
            .create_stream(JsonData::from(serde_json::json!({"k": "v"})))
            .unwrap();
        with_active.start_stream(stream_id).unwrap();
        let with_active_id = with_active.id();

        let without_active = make_session(None);
        let without_active_id = without_active.id();

        repository.add_session(with_active);
        repository.add_session(without_active);
        let handler = SessionQueryHandler::new(repository);

        let query_active_only = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                has_active_streams: Some(true),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };
        let result = QueryHandlerGat::handle(&handler, query_active_only).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert_eq!(response.sessions[0].id, with_active_id.into());

        let query_inactive_only = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                has_active_streams: Some(false),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };
        let result = QueryHandlerGat::handle(&handler, query_inactive_only).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert_eq!(response.sessions[0].id, without_active_id.into());
    }

    /// Locks in the exact-match state filter semantics that replaced the old
    /// in-process substring match (see `matches_filters`, removed in #391).
    /// `SessionFilters::state` is now typed as `SessionState` (#414), so a
    /// partial word like "complet" is rejected at compile time rather than
    /// silently substring-matching a "Completed" session; only a fellow
    /// non-matching variant can be exercised as the negative case here.
    /// The HTTP-boundary rejection of an actual malformed/partial `state`
    /// string (e.g. `?state=complet`) is covered separately by
    /// `axum_adapter::tests::search_sessions_route_rejects_unknown_state`.
    #[tokio::test]
    async fn test_search_sessions_state_filter_matches_only_specified_variant() {
        let repository = Arc::new(MockRepository::new());
        let mut session = make_session(None);
        session.close().unwrap(); // Active -> Completed
        repository.add_session(session);
        let handler = SessionQueryHandler::new(repository);

        // Non-matching variant: must not match the Completed session.
        let non_matching_query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                state: Some(SessionState::Active),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };
        let result = QueryHandlerGat::handle(&handler, non_matching_query).await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap().sessions.len(), 0);

        // Matching variant: matches exactly.
        let exact_query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters {
                state: Some(SessionState::Completed),
                ..Default::default()
            },
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };
        let result = QueryHandlerGat::handle(&handler, exact_query).await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap().sessions.len(), 1);
    }

    /// Regression test for the search endpoint's default scope: with no
    /// explicit `filters.state`, results must stay limited to active,
    /// non-expired sessions, matching the active-session default
    /// contract (`state == Active && !is_expired()`). Uses the real
    /// `GatInMemoryStreamRepository` (not `MockRepository`) so the criteria
    /// actually flow through `matches_criteria`, the same path `GET
    /// /pjs/sessions/search` exercises in production.
    #[tokio::test]
    async fn test_search_sessions_default_scope_excludes_non_active_and_expired() {
        use crate::infrastructure::GatInMemoryStreamRepository;

        let repository = Arc::new(GatInMemoryStreamRepository::new());

        let mut active = StreamSession::new(SessionConfig::default());
        active.activate().unwrap();
        let active_id = active.id();
        repository.save_session(active).await.unwrap();

        let mut completed = StreamSession::new(SessionConfig::default());
        completed.activate().unwrap();
        completed.close().unwrap();
        repository.save_session(completed).await.unwrap();

        struct PastClock;
        impl crate::domain::ports::TimeProvider for PastClock {
            fn now(&self) -> jiff::Timestamp {
                Timestamp::now() - jiff::SignedDuration::from_hours(2)
            }
        }
        let mut expired =
            StreamSession::with_time_provider(SessionConfig::default(), Arc::new(PastClock));
        expired.activate().unwrap();
        // The wire form drops the clock, so decoding restores the real one
        // and the session (created two hours ago, one-hour timeout) is expired.
        let expired: StreamSession =
            serde_json::from_value(serde_json::to_value(&expired).unwrap()).unwrap();
        assert!(expired.is_expired());
        repository.save_session(expired).await.unwrap();

        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: None,
            offset: None,
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(result.is_ok());
        let response = result.unwrap();
        assert_eq!(response.sessions.len(), 1);
        assert_eq!(response.sessions[0].id, active_id.into());
    }

    /// Regression test: `limit=0` and an offset beyond `MAX_PAGINATION_OFFSET`
    /// must not surface `SessionPagination::new()`'s `DomainError::InvalidInput`
    /// (which the HTTP layer maps to a 500). The handler must clamp both
    /// before they reach the repository. Uses the real
    /// `GatInMemoryStreamRepository` so the handler's pagination clamping is exercised end to end.
    #[tokio::test]
    async fn test_search_sessions_limit_zero_and_excessive_offset_do_not_error() {
        use crate::infrastructure::GatInMemoryStreamRepository;

        let repository = Arc::new(GatInMemoryStreamRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        repository.save_session(session).await.unwrap();
        let handler = SessionQueryHandler::new(repository);

        let query = SearchSessionsQuery {
            owner: Default::default(),
            filters: SessionFilters::default(),
            sort_by: None,
            sort_order: None,
            limit: Some(0),
            offset: Some(usize::MAX),
        };

        let result = QueryHandlerGat::handle(&handler, query).await;
        assert!(
            result.is_ok(),
            "expected clamped pagination, got {result:?}"
        );
        let response = result.unwrap();
        assert_eq!(response.total_count, 1);
        assert!(response.sessions.is_empty());
    }
}
