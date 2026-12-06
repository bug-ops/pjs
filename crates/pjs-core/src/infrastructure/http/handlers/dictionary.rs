//! HTTP handler for serving trained zstd dictionaries.
//!
//! The endpoint is placed inside `protected_routes()` so it inherits the
//! auth and rate-limit layers applied by the router factories in
//! [`crate::infrastructure::http::axum_adapter`].

use axum::{
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use pjson_rs_domain::value_objects::SessionId;

use crate::{
    domain::ports::{EventPublisherGat, StreamRepositoryGat, StreamStoreGat},
    infrastructure::http::axum_adapter::{PjsAppState, PjsError},
};

/// Serve the trained zstd dictionary for a session.
///
/// # Responses
///
/// | Status | Condition |
/// |--------|-----------|
/// | `200 OK` | Dictionary is trained; body is raw bytes with `Content-Type: application/zstd-dictionary` and `Cache-Control: private, max-age=300`. |
/// | `404 Not Found` | Session unknown or training not yet complete (fewer than `N_TRAIN` samples). |
/// | `400 Bad Request` | `session_id` path segment is not a valid session UUID. |
///
/// # Caching
///
/// `Cache-Control: private, max-age=300` (5 minutes). `immutable` is omitted
/// intentionally — the session may expire before the cache TTL, and serving a
/// stale dict to a new session would cause decompression errors.
pub async fn get_session_dictionary<R, P, S>(
    Path(session_id): Path<String>,
    State(state): State<PjsAppState<R, P, S>>,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let sid = SessionId::from_string(&session_id)
        .map_err(|_| PjsError::InvalidSessionId(session_id.clone()))?;

    let dict = state
        .dictionary_store
        .get_dictionary(sid)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, session_id = %sid, "failed to load session dictionary");
            PjsError::HttpError("failed to load dictionary".to_string())
        })?;

    let Some(dict) = dict else {
        return Ok((StatusCode::NOT_FOUND, "dictionary not yet trained").into_response());
    };

    // TrainedDictionary's type invariant guarantees len() <= 112 KiB —
    // no additional size check is needed here.
    //
    // Bytes::copy_from_slice performs a ~64 KiB memcpy per request (low frequency,
    // acceptable). The Arc remains in the store; the response body owns its slice.
    let body = Bytes::copy_from_slice(dict.as_bytes());

    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/zstd-dictionary"),
            (header::CACHE_CONTROL, "private, max-age=300"),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::to_bytes, http::Request, routing::get};
    use jiff::Timestamp;
    use std::{collections::HashMap, sync::Arc};
    use tower::ServiceExt;

    use crate::{
        compression::zstd::{MAX_DICT_SIZE, N_TRAIN, ZstdDictCompressor},
        domain::ports::dictionary_store::{DictionaryFuture, DictionaryStore, NoopDictionaryStore},
        domain::{
            aggregates::StreamSession,
            entities::Stream,
            events::DomainEvent,
            ports::{
                EventPublisherGat, PriorityDistribution, SessionHealthSnapshot, SessionPagination,
                SessionQueryCriteria, SessionQueryResult, StreamFilter, StreamRepositoryGat,
                StreamStatistics, StreamStoreGat, StreamTransition,
            },
            value_objects::{StreamId, TrainedDictionary},
        },
        infrastructure::{http::axum_adapter::PjsAppState, repositories::InMemoryDictionaryStore},
        security::CompressionBombDetector,
    };

    struct MockRepo(parking_lot::Mutex<HashMap<SessionId, StreamSession>>);
    impl MockRepo {
        fn new() -> Self {
            Self(parking_lot::Mutex::new(HashMap::new()))
        }
    }

    impl StreamRepositoryGat for MockRepo {
        async fn find_session(
            &self,
            sid: SessionId,
        ) -> crate::domain::DomainResult<Option<StreamSession>> {
            Ok(self.0.lock().get(&sid).cloned())
        }
        async fn save_session(&self, s: StreamSession) -> crate::domain::DomainResult<()> {
            self.0.lock().insert(s.id(), s);
            Ok(())
        }
        async fn create_stream_atomic(
            &self,
            sid: SessionId,
            source_data: crate::domain::value_objects::JsonData,
            config: Option<crate::domain::entities::stream::StreamConfig>,
        ) -> crate::domain::DomainResult<(StreamId, Vec<DomainEvent>)> {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            let stream_id = session.create_stream_with_config(source_data, config)?;
            Ok((stream_id, session.take_events().into_iter().collect()))
        }
        async fn start_stream_atomic(
            &self,
            sid: SessionId,
            stream_id: StreamId,
        ) -> crate::domain::DomainResult<Vec<DomainEvent>> {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            session.start_stream(stream_id)?;
            Ok(session.take_events().into_iter().collect())
        }
        async fn complete_stream_atomic(
            &self,
            sid: SessionId,
            stream_id: StreamId,
        ) -> crate::domain::DomainResult<Vec<DomainEvent>> {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            session.complete_stream(stream_id)?;
            Ok(session.take_events().into_iter().collect())
        }
        async fn create_stream_patch_frames_atomic(
            &self,
            sid: SessionId,
            stream_id: StreamId,
            priority_threshold: crate::domain::value_objects::Priority,
            max_frames: usize,
        ) -> crate::domain::DomainResult<(Vec<crate::domain::entities::Frame>, Vec<DomainEvent>)>
        {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            let frames =
                session.create_stream_patch_frames(stream_id, priority_threshold, max_frames)?;
            Ok((frames, session.take_events().into_iter().collect()))
        }
        async fn batch_generate_frames_atomic(
            &self,
            sid: SessionId,
            priority_threshold: crate::domain::value_objects::Priority,
            max_frames: usize,
        ) -> crate::domain::DomainResult<(Vec<crate::domain::entities::Frame>, Vec<DomainEvent>)>
        {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            let extracted =
                session.extract_prioritized_patches_for_active_streams(priority_threshold);
            let frames = session.commit_priority_frames(extracted, max_frames)?;
            Ok((frames, session.take_events().into_iter().collect()))
        }
        async fn close_session_atomic(
            &self,
            sid: SessionId,
        ) -> crate::domain::DomainResult<Vec<DomainEvent>> {
            let mut sessions = self.0.lock();
            let session = sessions.get_mut(&sid).ok_or_else(|| {
                crate::domain::DomainError::SessionNotFound(format!("Session {sid} not found"))
            })?;
            session.close()?;
            Ok(session.take_events().into_iter().collect())
        }
        async fn remove_session(&self, sid: SessionId) -> crate::domain::DomainResult<()> {
            self.0.lock().remove(&sid);
            Ok(())
        }
        async fn find_active_sessions(&self) -> crate::domain::DomainResult<Vec<StreamSession>> {
            Ok(self.0.lock().values().cloned().collect())
        }
        async fn find_sessions_by_criteria(
            &self,
            _: SessionQueryCriteria,
            p: SessionPagination,
        ) -> crate::domain::DomainResult<SessionQueryResult> {
            let all: Vec<_> = self.0.lock().values().cloned().collect();
            let total = all.len();
            let page: Vec<_> = all.into_iter().skip(p.offset()).take(p.limit()).collect();
            let has_more = p.offset() + page.len() < total;
            Ok(SessionQueryResult {
                sessions: page,
                total_count: total,
                has_more,
                query_duration_ms: 0,
                scan_limit_reached: false,
            })
        }
        async fn get_session_health(
            &self,
            session_id: SessionId,
        ) -> crate::domain::DomainResult<SessionHealthSnapshot> {
            Ok(SessionHealthSnapshot {
                session_id,
                is_healthy: true,
                active_streams: 0,
                total_frames: 0,
                last_activity: Timestamp::now(),
                error_rate: 0.0,
                metrics: HashMap::new(),
            })
        }
        async fn session_exists(&self, sid: SessionId) -> crate::domain::DomainResult<bool> {
            Ok(self.0.lock().contains_key(&sid))
        }
    }

    struct MockPublisher;
    impl EventPublisherGat for MockPublisher {
        async fn publish(&self, _: DomainEvent) -> crate::domain::DomainResult<()> {
            Ok(())
        }
        async fn publish_batch(&self, _: Vec<DomainEvent>) -> crate::domain::DomainResult<()> {
            Ok(())
        }
    }

    struct MockStore;
    impl StreamStoreGat for MockStore {
        async fn store_stream(&self, _: Stream) -> crate::domain::DomainResult<()> {
            Ok(())
        }
        async fn get_stream(&self, _: StreamId) -> crate::domain::DomainResult<Option<Stream>> {
            Ok(None)
        }
        async fn delete_stream(&self, _: StreamId) -> crate::domain::DomainResult<()> {
            Ok(())
        }
        async fn list_streams_for_session(
            &self,
            _: SessionId,
        ) -> crate::domain::DomainResult<Vec<Stream>> {
            Ok(vec![])
        }
        async fn find_streams_by_session(
            &self,
            _: SessionId,
            _: StreamFilter,
        ) -> crate::domain::DomainResult<Vec<Stream>> {
            Ok(vec![])
        }
        async fn update_stream_status(
            &self,
            _: StreamId,
            _: StreamTransition,
        ) -> crate::domain::DomainResult<()> {
            Ok(())
        }
        async fn get_stream_statistics(
            &self,
            _: StreamId,
        ) -> crate::domain::DomainResult<StreamStatistics> {
            Ok(StreamStatistics {
                total_frames: 0,
                total_bytes: 0,
                priority_distribution: PriorityDistribution::default(),
                avg_frame_size: 0.0,
                creation_time: Timestamp::now(),
                completion_time: None,
                processing_duration: None,
            })
        }
    }

    /// [`DictionaryStore`] whose `get_dictionary` always fails with a
    /// sentinel-bearing error, used to verify the 500 response body never
    /// leaks the underlying error's `Display` text.
    struct FailingDictionaryStore;
    impl DictionaryStore for FailingDictionaryStore {
        fn get_dictionary<'a>(
            &'a self,
            _: SessionId,
        ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
            Box::pin(async {
                Err(crate::domain::DomainError::Logic(
                    "SENTINEL: /var/lib/pjs/secrets.db unreachable".to_string(),
                ))
            })
        }

        fn train_if_ready<'a>(&'a self, _: SessionId, _: Vec<u8>) -> DictionaryFuture<'a, ()> {
            Box::pin(async { Ok(()) })
        }
    }

    fn build_router(
        dict_store: Arc<dyn crate::domain::ports::dictionary_store::DictionaryStore>,
    ) -> Router {
        let state = PjsAppState::<MockRepo, MockPublisher, MockStore>::with_dictionary_store(
            Arc::new(MockRepo::new()),
            Arc::new(MockPublisher),
            Arc::new(MockStore),
            dict_store,
        );
        Router::new()
            .route(
                "/pjs/sessions/{session_id}/dictionary",
                get(get_session_dictionary::<MockRepo, MockPublisher, MockStore>),
            )
            .with_state(state)
    }

    #[tokio::test]
    async fn test_dictionary_endpoint_404_when_no_dict() {
        let router = build_router(Arc::new(NoopDictionaryStore));
        let sid = SessionId::new();
        let req = Request::builder()
            .uri(format!("/pjs/sessions/{sid}/dictionary"))
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn test_dictionary_endpoint_200_after_register() {
        let store = Arc::new(InMemoryDictionaryStore::new(
            Arc::new(CompressionBombDetector::default()),
            MAX_DICT_SIZE,
        ));
        let samples: Vec<Vec<u8>> = (0..N_TRAIN)
            .map(|i| format!(r#"{{"n":{i},"v":"x"}}"#).into_bytes())
            .collect();
        let dict = ZstdDictCompressor::train(&samples, MAX_DICT_SIZE).unwrap();
        let sid = SessionId::new();
        store.register(sid, dict).unwrap();

        let router = build_router(store);
        let req = Request::builder()
            .uri(format!("/pjs/sessions/{sid}/dictionary"))
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            "application/zstd-dictionary"
        );
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).unwrap(),
            "private, max-age=300"
        );
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(!body.is_empty());
    }

    #[tokio::test]
    async fn test_dictionary_endpoint_invalid_session_id_returns_400() {
        let router = build_router(Arc::new(NoopDictionaryStore));
        let req = Request::builder()
            .uri("/pjs/sessions/not-a-valid-uuid/dictionary")
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_dictionary_endpoint_store_error_does_not_leak_details() {
        let router = build_router(Arc::new(FailingDictionaryStore));
        let sid = SessionId::new();
        let req = Request::builder()
            .uri(format!("/pjs/sessions/{sid}/dictionary"))
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.unwrap();

        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body_text = String::from_utf8_lossy(&body);
        assert!(
            !body_text.contains("SENTINEL"),
            "response body leaked internal error details: {body_text}"
        );
    }
}
