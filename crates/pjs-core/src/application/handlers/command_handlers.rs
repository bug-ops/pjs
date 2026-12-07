//! Command handlers implementing business use cases

use crate::{
    application::{ApplicationError, ApplicationResult, commands::*, handlers::CommandHandlerGat},
    domain::{
        aggregates::StreamSession,
        config::limits::MAX_FRAMES_PER_REQUEST,
        entities::Frame,
        events::DomainEvent,
        ports::{DictionaryStore, EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
        value_objects::{SessionId, StreamId},
    },
};
use std::sync::Arc;

/// Handler for session management commands.
///
/// Frame-generating commands feed accepted payloads into the
/// [`DictionaryStore`] training corpus and append the frames to the
/// [`FrameStoreGat`] that backs `GET /pjs/sessions/{id}/streams/{id}/frames`.
/// The composition root chooses both adapters.
pub struct SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + 'static,
    P: EventPublisherGat + 'static,
    F: FrameStoreGat + 'static,
{
    repository: Arc<R>,
    event_publisher: Arc<P>,
    dictionary_store: Arc<dyn DictionaryStore>,
    frame_store: Arc<F>,
}

impl<R, P, F> std::fmt::Debug for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + 'static,
    P: EventPublisherGat + 'static,
    F: FrameStoreGat + 'static,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionCommandHandler")
            .finish_non_exhaustive()
    }
}

impl<R, P, F> SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + 'static,
    P: EventPublisherGat + 'static,
    F: FrameStoreGat + 'static,
{
    /// Create a handler from its ports.
    ///
    /// Pass [`NoopDictionaryStore`](crate::domain::ports::NoopDictionaryStore)
    /// to disable dictionary training.
    pub fn new(
        repository: Arc<R>,
        event_publisher: Arc<P>,
        dictionary_store: Arc<dyn DictionaryStore>,
        frame_store: Arc<F>,
    ) -> Self {
        Self {
            repository,
            event_publisher,
            dictionary_store,
            frame_store,
        }
    }

    /// Feed accepted frame payloads into the per-session training corpus for
    /// as long as the store wants samples.
    ///
    /// Training is best-effort: the first failure is logged and ends the
    /// batch without failing the command.
    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    async fn train_from_frames(&self, session_id: SessionId, frames: &[Frame]) {
        for frame in frames {
            if !self.dictionary_store.wants_samples(session_id) {
                return;
            }
            let Ok(bytes) = serde_json::to_vec(frame.body()) else {
                continue;
            };
            if let Err(error) = self
                .dictionary_store
                .train_if_ready(session_id, bytes)
                .await
            {
                tracing::warn!(%session_id, %error, "dictionary training failed");
                return;
            }
        }
    }

    /// Publish the events of a mutation, first dropping the stored frames of
    /// every stream the session evicted.
    async fn dispatch_events(&self, events: Vec<DomainEvent>) -> ApplicationResult<()> {
        for event in &events {
            if let DomainEvent::StreamEvicted { stream_id, .. } = event {
                self.delete_frames(*stream_id).await;
            }
        }
        self.event_publisher
            .publish_batch(events)
            .await
            .map_err(ApplicationError::Domain)
    }

    /// Best-effort removal: the mutation that orphaned the frames is already
    /// committed.
    async fn delete_frames(&self, stream_id: StreamId) {
        if let Err(error) = self.frame_store.delete_frames_for_stream(stream_id).await {
            tracing::warn!(%stream_id, %error, "failed to delete the frames of a stream");
        }
    }

    /// Best-effort removal of the frames of every stream a closed session
    /// still retains.
    async fn delete_session_frames(&self, session_id: SessionId) {
        match self.repository.find_session(session_id).await {
            Ok(Some(session)) => {
                for (stream_id, _) in session.streams().iter() {
                    self.delete_frames(stream_id).await;
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%session_id, %error, "failed to list frames of a closed session");
            }
        }
    }

    /// Store the frames of one stream. A concurrent command may evict the
    /// stream between its commit and this append, after its cleanup already
    /// ran, so a stream that is gone has its frames deleted again.
    async fn persist_frames(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        frames: Vec<Frame>,
    ) -> ApplicationResult<()> {
        if frames.is_empty() {
            return Ok(());
        }
        self.frame_store
            .append_frames(stream_id, frames)
            .await
            .map_err(ApplicationError::Domain)?;
        match self.repository.stream_exists(session_id, stream_id).await {
            Ok(true) => {}
            Ok(false) => self.delete_frames(stream_id).await,
            Err(error) => tracing::warn!(%stream_id, %error, "failed to re-check the stream"),
        }
        Ok(())
    }

    /// Persist a mutated session and publish its accumulated domain events.
    ///
    /// Events are drained from `session` before the persisted clone is taken,
    /// so the stored copy's `pending_events` buffer is empty and each
    /// subsequent call only publishes events produced since the last save.
    /// If `save_session` fails after the drain, those events are discarded
    /// rather than retried — there is no path back into `pending_events`.
    async fn save_and_publish(&self, session: &mut StreamSession) -> ApplicationResult<()>
    where
        R: StreamRepositoryGat + Send + Sync,
        P: EventPublisherGat + Send + Sync,
    {
        let events: Vec<_> = session.take_events().into_iter().collect();
        self.repository
            .save_session(session.clone())
            .await
            .map_err(ApplicationError::Domain)?;
        self.dispatch_events(events).await
    }

    /// Persist generated frames into the [`FrameStoreGat`], grouping by
    /// `stream_id` so a single batch may span multiple streams.
    async fn persist_frames_grouped_by_stream(
        &self,
        session_id: SessionId,
        frames: &[Frame],
    ) -> ApplicationResult<()> {
        if frames.is_empty() {
            return Ok(());
        }
        let mut buckets: std::collections::HashMap<StreamId, Vec<Frame>> =
            std::collections::HashMap::new();
        for frame in frames {
            buckets
                .entry(frame.stream_id())
                .or_default()
                .push(frame.clone());
        }
        for (stream_id, group) in buckets {
            self.persist_frames(session_id, stream_id, group).await?;
        }
        Ok(())
    }
}

impl<R, P, F> CommandHandlerGat<CreateSessionCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = SessionId;

    async fn handle(&self, command: CreateSessionCommand) -> ApplicationResult<Self::Response> {
        // Create new session
        let mut session = StreamSession::new(command.config);

        session.set_client(command.client);

        // Activate session
        session.activate().map_err(ApplicationError::Domain)?;

        let session_id = session.id();

        self.save_and_publish(&mut session).await?;

        Ok(session_id)
    }
}

impl<R, P, F> CommandHandlerGat<CreateStreamCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = StreamId;

    async fn handle(&self, command: CreateStreamCommand) -> ApplicationResult<Self::Response> {
        CommandValidator::validate_create_stream(&command)
            .map_err(|errors| ApplicationError::Validation(errors.join("; ")))?;

        // Atomic per-session read-modify-write (#457): a plain load +
        // mutate + save cycle can race under a concurrent mutation of
        // the same session (e.g. a completion) and silently drop one
        // side's update to SessionStats.
        let (stream_id, events) = self
            .repository
            .create_stream_atomic(
                command.session_id.into(),
                command.source_data,
                command.config,
            )
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        self.dispatch_events(events).await?;

        Ok(stream_id)
    }
}

impl<R, P, F> CommandHandlerGat<StartStreamCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: StartStreamCommand) -> ApplicationResult<Self::Response> {
        // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
        let events = self
            .repository
            .start_stream_atomic(command.session_id.into(), command.stream_id.into())
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        self.dispatch_events(events).await?;

        Ok(())
    }
}

impl<R, P, F> CommandHandlerGat<CompleteStreamCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: CompleteStreamCommand) -> ApplicationResult<Self::Response> {
        // Atomic per-session read-modify-write (#457): a plain load +
        // mutate + save cycle can race under concurrent completions for
        // the same session and silently drop one update to SessionStats.
        let events = self
            .repository
            .complete_stream_atomic(command.session_id.into(), command.stream_id.into())
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        self.dispatch_events(events).await?;

        Ok(())
    }
}

impl<R, P, F> CommandHandlerGat<CancelStreamCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: CancelStreamCommand) -> ApplicationResult<Self::Response> {
        // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
        let events = self
            .repository
            .cancel_stream_atomic(command.session_id.into(), command.stream_id.into())
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                crate::domain::DomainError::StreamNotFound(_) => {
                    ApplicationError::NotFound(format!("Stream {} not found", command.stream_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        self.dispatch_events(events).await?;

        Ok(())
    }
}

impl<R, P, F> CommandHandlerGat<GenerateFramesCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = Vec<Frame>;

    async fn handle(&self, command: GenerateFramesCommand) -> ApplicationResult<Self::Response> {
        CommandValidator::validate_generate_frames(&command)
            .map_err(|errors| ApplicationError::Validation(errors.join("; ")))?;

        // Generate frames through the aggregate root so session-level
        // stats and events stay consistent with the child stream mutation.
        let priority = command
            .priority_threshold
            .try_into()
            .map_err(ApplicationError::Domain)?;

        // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
        let (frames, events) = self
            .repository
            .generate_stream_frames_atomic(
                command.session_id.into(),
                command.stream_id.into(),
                priority,
                command.max_frames,
            )
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                crate::domain::DomainError::StreamNotFound(_) => {
                    ApplicationError::NotFound(format!("Stream {} not found", command.stream_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        // The commit completed the stream and released its source data, so
        // these frames are the only copy of the document: store them first,
        // and let no publish failure keep them from the caller. The events
        // are already drained from the session, so they are published even
        // when storing fails.
        let persisted = self
            .persist_frames(
                command.session_id.into(),
                command.stream_id.into(),
                frames.clone(),
            )
            .await;
        if let Err(error) = self.dispatch_events(events).await {
            tracing::warn!(stream_id = %command.stream_id, %error, "failed to publish events");
        }
        persisted?;

        // WebSocket frame production runs through a disjoint session model
        // (`infrastructure/websocket`) and does not increment this counter, so
        // `pjs_frames_total` reflects HTTP throughput only — see #239.
        #[cfg(feature = "metrics")]
        metrics::counter!("pjs_frames_total").increment(frames.len() as u64);

        // Feed accepted frame payloads into the per-session training corpus
        // so the dictionary endpoint becomes reachable end-to-end.
        #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
        self.train_from_frames(command.session_id.into(), &frames)
            .await;

        Ok(frames)
    }
}

impl<R, P, F> CommandHandlerGat<BatchGenerateFramesCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = Vec<Frame>;

    async fn handle(
        &self,
        command: BatchGenerateFramesCommand,
    ) -> ApplicationResult<Self::Response> {
        // Atomic per-session read-modify-write (#457, #477): see
        // CreateStreamCommand. Events publish before any fallible step
        // below, because they cannot be recovered once drained. Trade-off here specifically: if
        // `persist_frames_grouped_by_stream` fails partway through a
        // multi-stream batch, `FramesBatched` and session stats are
        // already committed while `GET .../frames` may return fewer
        // frames than were reported — accepted as consistent with
        // GenerateFramesCommand rather than left silently divergent.
        let priority = command
            .priority_threshold
            .try_into()
            .map_err(ApplicationError::Domain)?;

        let (frames, events) = self
            .repository
            .batch_generate_frames_atomic(command.session_id.into(), priority, command.max_frames)
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        self.dispatch_events(events).await?;

        // WebSocket frame production runs through a disjoint session model
        // (`infrastructure/websocket`) and does not increment this counter, so
        // `pjs_frames_total` reflects HTTP throughput only — see #239.
        #[cfg(feature = "metrics")]
        metrics::counter!("pjs_frames_total").increment(frames.len() as u64);

        // Feed accepted frame payloads into the per-session training corpus
        // so the dictionary endpoint becomes reachable end-to-end.
        #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
        self.train_from_frames(command.session_id.into(), &frames)
            .await;

        // Persist generated frames so GET /streams/{id}/frames can return them.
        // Frames may span multiple streams in a batch; group by stream_id.
        self.persist_frames_grouped_by_stream(command.session_id.into(), &frames)
            .await?;

        Ok(frames)
    }
}

impl<R, P, F> CommandHandlerGat<CloseSessionCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: CloseSessionCommand) -> ApplicationResult<Self::Response> {
        // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
        let events = self
            .repository
            .close_session_atomic(command.session_id.into())
            .await
            .map_err(|e| match e {
                crate::domain::DomainError::SessionNotFound(_) => {
                    ApplicationError::NotFound(format!("Session {} not found", command.session_id))
                }
                other => ApplicationError::Domain(other),
            })?;

        let session_id = command.session_id.into();
        self.delete_session_frames(session_id).await;
        if let Err(error) = self.dictionary_store.evict_session(session_id).await {
            tracing::warn!(%session_id, %error, "failed to evict the session dictionary");
        }

        self.dispatch_events(events).await
    }
}

/// Validates commands at the application boundary, before they reach the
/// domain layer.
///
/// Invoked as the first statement of [`CommandHandlerGat::handle`] for
/// [`CreateStreamCommand`] and [`GenerateFramesCommand`] on [`SessionCommandHandler`] — ahead of any
/// session lookup, so a malformed request fails with
/// [`ApplicationError::Validation`] (HTTP 400) instead of a later domain
/// error or a misleading 404/500.
pub struct CommandValidator;

impl CommandValidator {
    /// Validate CreateStreamCommand
    pub fn validate_create_stream(command: &CreateStreamCommand) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if command.source_data.is_null() {
            errors.push("source_data cannot be null".to_string());
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Validate GenerateFramesCommand
    pub fn validate_generate_frames(command: &GenerateFramesCommand) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if command.max_frames.get() > MAX_FRAMES_PER_REQUEST {
            errors.push(format!("max_frames cannot exceed {MAX_FRAMES_PER_REQUEST}"));
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ports::FrameStoreGat;
    use crate::domain::value_objects::JsonData;
    use crate::domain::{aggregates::ClientInfo, ports::NoopDictionaryStore};
    use crate::domain::{
        aggregates::stream_session::SessionConfig, events::DomainEvent, ports::EventPublisherGat,
    };
    use crate::infrastructure::adapters::InMemoryFrameStore;
    use crate::test_support::{MockRepository, NoopEventPublisher};
    use core::assert_matches;

    /// Event publisher that records each `publish_batch` call as its own
    /// batch, so a test can inspect exactly which events each command's
    /// `save_and_publish` call emitted.
    struct RecordingEventPublisher {
        batches: parking_lot::Mutex<Vec<Vec<DomainEvent>>>,
    }

    impl RecordingEventPublisher {
        fn new() -> Self {
            Self {
                batches: parking_lot::Mutex::new(Vec::new()),
            }
        }

        fn batches(&self) -> Vec<Vec<DomainEvent>> {
            self.batches.lock().clone()
        }
    }

    impl EventPublisherGat for RecordingEventPublisher {
        async fn publish(&self, event: DomainEvent) -> crate::domain::DomainResult<()> {
            self.batches.lock().push(vec![event]);
            Ok(())
        }

        async fn publish_batch(&self, events: Vec<DomainEvent>) -> crate::domain::DomainResult<()> {
            self.batches.lock().push(events);
            Ok(())
        }
    }

    /// Event publisher that records every published event, for asserting on
    /// what actually got published rather than merely whether the handler
    /// returned `Ok`.
    struct TrackingEventPublisher {
        published: parking_lot::Mutex<Vec<DomainEvent>>,
    }

    impl TrackingEventPublisher {
        fn new() -> Self {
            Self {
                published: parking_lot::Mutex::new(Vec::new()),
            }
        }

        fn published_events(&self) -> Vec<DomainEvent> {
            self.published.lock().clone()
        }
    }

    impl EventPublisherGat for TrackingEventPublisher {
        async fn publish(&self, event: DomainEvent) -> crate::domain::DomainResult<()> {
            self.published.lock().push(event);
            Ok(())
        }

        async fn publish_batch(&self, events: Vec<DomainEvent>) -> crate::domain::DomainResult<()> {
            self.published.lock().extend(events);
            Ok(())
        }
    }

    /// Frame store whose `append_frames` always fails, for testing that a
    /// downstream persistence failure doesn't discard events already
    /// drained from the session's atomic mutation.
    struct FailingFrameStore;

    impl crate::domain::ports::FrameStoreGat for FailingFrameStore {
        async fn append_frames(
            &self,
            _stream_id: StreamId,
            _frames: Vec<Frame>,
        ) -> crate::domain::DomainResult<()> {
            Err(crate::domain::DomainError::InvalidInput(
                "simulated frame store failure".to_string(),
            ))
        }

        async fn get_frames(
            &self,
            _stream_id: StreamId,
            _since_sequence: Option<u64>,
            _priority_filter: Option<crate::domain::value_objects::Priority>,
            _limit: Option<usize>,
        ) -> crate::domain::DomainResult<crate::domain::ports::FrameStorePage> {
            Ok(crate::domain::ports::FrameStorePage {
                frames: Vec::new(),
                total_matching: 0,
            })
        }

        async fn delete_frames_for_stream(
            &self,
            _stream_id: StreamId,
        ) -> crate::domain::DomainResult<()> {
            Ok(())
        }
    }
    /// Frame store that records deletions and refuses them.
    #[derive(Default)]
    struct UndeletableFrameStore(parking_lot::Mutex<Vec<StreamId>>);

    impl FrameStoreGat for UndeletableFrameStore {
        async fn append_frames(
            &self,
            _: StreamId,
            _: Vec<Frame>,
        ) -> crate::domain::DomainResult<()> {
            Ok(())
        }

        async fn get_frames(
            &self,
            _: StreamId,
            _: Option<u64>,
            _: Option<crate::domain::value_objects::Priority>,
            _: Option<usize>,
        ) -> crate::domain::DomainResult<crate::domain::ports::FrameStorePage> {
            Ok(crate::domain::ports::FrameStorePage {
                frames: Vec::new(),
                total_matching: 0,
            })
        }

        async fn delete_frames_for_stream(
            &self,
            stream_id: StreamId,
        ) -> crate::domain::DomainResult<()> {
            self.0.lock().push(stream_id);
            Err(crate::domain::DomainError::Logic("undeletable".to_string()))
        }
    }

    fn handler_over<F: FrameStoreGat + Send + Sync>(
        repository: Arc<MockRepository>,
        frame_store: Arc<F>,
    ) -> SessionCommandHandler<MockRepository, NoopEventPublisher, F> {
        SessionCommandHandler::new(
            repository,
            Arc::new(NoopEventPublisher),
            Arc::new(NoopDictionaryStore),
            frame_store,
        )
    }

    #[tokio::test]
    async fn test_eviction_deletes_frames_and_a_deletion_failure_is_not_propagated() {
        let repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        let mut ids = Vec::new();
        for _ in 0..crate::domain::config::MAX_FINISHED_STREAMS_PER_SESSION {
            let id = session.create_stream(JsonData::Null).unwrap();
            session.cancel_stream(id).unwrap();
            ids.push(id);
        }
        let last = session.create_stream(JsonData::Null).unwrap();
        session.take_events();
        repository.add_session(session);
        let frame_store = Arc::new(UndeletableFrameStore::default());
        let handler = handler_over(repository, frame_store.clone());

        handler
            .handle(CancelStreamCommand {
                session_id: session_id.into(),
                stream_id: last.into(),
            })
            .await
            .unwrap();

        assert_eq!(*frame_store.0.lock(), [ids[0]]);
    }

    /// A session holding one streaming stream, ready for generation.
    fn session_with_streaming_stream(repository: &MockRepository) -> (SessionId, StreamId) {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        let stream_id = session.create_stream(JsonData::Bool(true)).unwrap();
        session.start_stream(stream_id).unwrap();
        session.take_events();
        repository.add_session(session);
        (session_id, stream_id)
    }

    fn generate_command(session_id: SessionId, stream_id: StreamId) -> GenerateFramesCommand {
        GenerateFramesCommand {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
            max_frames: std::num::NonZeroUsize::MIN,
        }
    }

    #[tokio::test]
    async fn test_generate_frames_survives_a_publish_failure() {
        use crate::infrastructure::adapters::InMemoryFrameStore;

        struct FailingPublisher;
        impl EventPublisherGat for FailingPublisher {
            async fn publish(&self, _: DomainEvent) -> crate::domain::DomainResult<()> {
                Err(crate::domain::DomainError::Logic("down".to_string()))
            }

            async fn publish_batch(&self, _: Vec<DomainEvent>) -> crate::domain::DomainResult<()> {
                Err(crate::domain::DomainError::Logic("down".to_string()))
            }
        }
        let repository = Arc::new(MockRepository::new());
        let (session_id, stream_id) = session_with_streaming_stream(&repository);
        let frame_store = Arc::new(InMemoryFrameStore::new());
        let handler = SessionCommandHandler::new(
            repository,
            Arc::new(FailingPublisher),
            Arc::new(NoopDictionaryStore),
            frame_store.clone(),
        );

        let frames = handler
            .handle(generate_command(session_id, stream_id))
            .await
            .unwrap();

        let page = frame_store
            .get_frames(stream_id, None, None, None)
            .await
            .unwrap();
        assert_eq!(page.total_matching, frames.len());
    }

    #[tokio::test]
    async fn test_close_session_deletes_frames_of_retained_streams() {
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let repository = Arc::new(MockRepository::new());
        let (session_id, stream_id) = session_with_streaming_stream(&repository);
        let frame_store = Arc::new(InMemoryFrameStore::new());
        let handler = handler_over(repository, frame_store.clone());
        handler
            .handle(generate_command(session_id, stream_id))
            .await
            .unwrap();

        handler
            .handle(CloseSessionCommand {
                session_id: session_id.into(),
            })
            .await
            .unwrap();

        let page = frame_store
            .get_frames(stream_id, None, None, None)
            .await
            .unwrap();
        assert_eq!(page.total_matching, 0);
    }

    #[tokio::test]
    async fn test_close_session_ignores_a_frame_deletion_failure() {
        let repository = Arc::new(MockRepository::new());
        let (session_id, stream_id) = session_with_streaming_stream(&repository);
        let frame_store = Arc::new(UndeletableFrameStore::default());
        let handler = handler_over(repository, frame_store.clone());

        handler
            .handle(CloseSessionCommand {
                session_id: session_id.into(),
            })
            .await
            .unwrap();

        assert_eq!(*frame_store.0.lock(), [stream_id]);
    }

    #[tokio::test]
    async fn test_frames_appended_for_an_evicted_stream_are_deleted_again() {
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let repository = Arc::new(MockRepository::new());
        let session = StreamSession::new(SessionConfig::default());
        let session_id = session.id();
        repository.add_session(session);
        let frame_store = Arc::new(InMemoryFrameStore::new());
        let handler = handler_over(repository, frame_store.clone());
        let evicted = StreamId::new();

        handler
            .persist_frames(session_id, evicted, vec![Frame::complete(evicted, 1, None)])
            .await
            .unwrap();

        let page = frame_store
            .get_frames(evicted, None, None, None)
            .await
            .unwrap();
        assert_eq!(page.total_matching, 0);
    }

    #[tokio::test]
    async fn test_cancel_stream_releases_slot_and_rejects_repeat() {
        let repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let stream_id = session.create_stream(JsonData::Null).unwrap();
        let session_id = session.id();
        session.take_events();
        repository.add_session(session);
        let publisher = Arc::new(TrackingEventPublisher::new());
        let handler = SessionCommandHandler::new(
            repository.clone(),
            publisher.clone(),
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );
        let command = CancelStreamCommand {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
        };

        handler.handle(command.clone()).await.unwrap();

        let stored = repository.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(stored.stats().active_streams, 0);
        assert_matches!(
            publisher.published_events().as_slice(),
            [DomainEvent::StreamCancelled { .. }]
        );
        assert_matches!(
            handler.handle(command).await,
            Err(ApplicationError::Domain(
                crate::domain::DomainError::InvalidStateTransition(_)
            ))
        );
        assert_matches!(
            handler
                .handle(CancelStreamCommand {
                    session_id: session_id.into(),
                    stream_id: StreamId::new().into(),
                })
                .await,
            Err(ApplicationError::NotFound(_))
        );
    }

    #[tokio::test]
    async fn test_create_session_command() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let command = CreateSessionCommand {
            config: SessionConfig::default(),
            client: ClientInfo {
                label: Some("test-client".into()),
                user_agent: None,
                ip: None,
            },
        };

        let result = handler.handle(command).await;
        assert!(result.is_ok());

        let session_id = result.unwrap();

        // Verify session was saved
        let saved_session = repository.find_session(session_id).await.unwrap();
        assert!(saved_session.is_some());
    }

    #[tokio::test]
    async fn test_session_command_handler_creation() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher.clone(),
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        assert!(std::ptr::eq(
            handler.repository.as_ref(),
            repository.as_ref()
        ));
        assert!(std::ptr::eq(
            handler.event_publisher.as_ref(),
            event_publisher.as_ref()
        ));
    }

    #[tokio::test]
    async fn test_create_session_with_full_client_info() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let command = CreateSessionCommand {
            config: SessionConfig::default(),
            client: ClientInfo {
                label: Some("test-client".into()),
                user_agent: Some("Mozilla/5.0".into()),
                ip: Some(std::net::Ipv4Addr::LOCALHOST.into()),
            },
        };

        let result = handler.handle(command).await;
        assert!(result.is_ok());

        let session_id = result.unwrap();
        let saved_session = repository.find_session(session_id).await.unwrap();
        assert!(saved_session.is_some());
    }

    #[tokio::test]
    async fn test_create_session_without_client_info() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let command = CreateSessionCommand {
            config: SessionConfig::default(),
            client: ClientInfo::default(),
        };

        let result = handler.handle(command).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_create_stream_command() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // First create a session
        let create_session_cmd = CreateSessionCommand {
            config: SessionConfig::default(),
            client: ClientInfo::default(),
        };

        let session_id = handler.handle(create_session_cmd).await.unwrap();

        // Then create a stream
        let create_stream_cmd = CreateStreamCommand {
            session_id: session_id.into(),
            source_data: serde_json::json!({"test": "data"}).into(),
            config: None,
        };

        let result = handler.handle(create_stream_cmd).await;
        assert!(result.is_ok());

        let stream_id = result.unwrap();
        assert_ne!(stream_id, StreamId::new()); // Should be a valid stream ID
    }

    #[tokio::test]
    async fn test_create_stream_with_config() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // Create session first
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        // Create stream with config
        let stream_config = crate::domain::entities::stream::StreamConfig::default();
        let create_stream_cmd = CreateStreamCommand {
            session_id: session_id.into(),
            source_data: serde_json::json!({"test": "data"}).into(),
            config: Some(stream_config),
        };

        let result = handler.handle(create_stream_cmd).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_create_stream_session_not_found() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let non_existent_session_id = SessionId::new();
        let create_stream_cmd = CreateStreamCommand {
            session_id: non_existent_session_id.into(),
            source_data: serde_json::json!({"test": "data"}).into(),
            config: None,
        };

        let result = handler.handle(create_stream_cmd).await;
        assert!(result.is_err());
        assert_matches!(result.err().unwrap(), ApplicationError::NotFound(_));
    }

    #[tokio::test]
    async fn test_start_stream_command() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // Create session and stream first
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"test": "data"}).into(),
                config: None,
            })
            .await
            .unwrap();

        // Start the stream
        let start_stream_cmd = StartStreamCommand {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
        };

        let result = handler.handle(start_stream_cmd).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_start_stream_session_not_found() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let start_stream_cmd = StartStreamCommand {
            session_id: SessionId::new().into(),
            stream_id: StreamId::new().into(),
        };

        let result = handler.handle(start_stream_cmd).await;
        assert!(result.is_err());
        assert_matches!(result.err().unwrap(), ApplicationError::NotFound(_));
    }

    #[tokio::test]
    async fn test_complete_stream_command() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // Create session, stream, and start it
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"test": "data"}).into(),
                config: None,
            })
            .await
            .unwrap();

        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // Complete the stream
        let complete_stream_cmd = CompleteStreamCommand {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            checksum: Some("abc123".to_string()),
        };

        let result = handler.handle(complete_stream_cmd).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_complete_stream_without_checksum() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // Create and start stream
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"test": "data"}).into(),
                config: None,
            })
            .await
            .unwrap();

        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // Complete without checksum
        let complete_stream_cmd = CompleteStreamCommand {
            session_id: session_id.into(),
            stream_id: stream_id.into(),
            checksum: None,
        };

        let result = handler.handle(complete_stream_cmd).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_close_session_command() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // Create session first
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        // Close the session
        let close_session_cmd = CloseSessionCommand {
            session_id: session_id.into(),
        };

        let result = handler.handle(close_session_cmd).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_close_session_not_found() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let close_session_cmd = CloseSessionCommand {
            session_id: SessionId::new().into(),
        };

        let result = handler.handle(close_session_cmd).await;
        assert!(result.is_err());
        assert_matches!(result.err().unwrap(), ApplicationError::NotFound(_));
    }

    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    mod dictionary_wiring {
        //! Regression tests for issue #224 — frame-ingest must feed the per-session
        //! training corpus so that `GET /pjs/sessions/{id}/dictionary` becomes
        //! reachable end-to-end.
        use super::*;
        use crate::{
            compression::zstd::N_TRAIN,
            domain::{
                entities::Frame,
                ports::{DictionaryFuture, DictionaryStore},
            },
            infrastructure::repositories::InMemoryDictionaryStore,
            security::CompressionBombDetector,
        };
        use pjson_rs_domain::value_objects::{JsonData, StreamId, TrainedDictionary};
        use std::sync::atomic::{AtomicUsize, Ordering};

        /// Counts every `train_if_ready` invocation so a test can verify the
        /// command handler reaches the dictionary store at all.
        struct CountingDictionaryStore {
            inner: InMemoryDictionaryStore,
            calls: AtomicUsize,
        }

        impl CountingDictionaryStore {
            fn new() -> Self {
                Self {
                    inner: InMemoryDictionaryStore::new(
                        Arc::new(CompressionBombDetector::default()),
                        64 * 1024,
                    ),
                    calls: AtomicUsize::new(0),
                }
            }

            fn call_count(&self) -> usize {
                self.calls.load(Ordering::SeqCst)
            }
        }

        impl DictionaryStore for CountingDictionaryStore {
            fn get_dictionary<'a>(
                &'a self,
                session_id: SessionId,
            ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
                self.inner.get_dictionary(session_id)
            }

            fn train_if_ready<'a>(
                &'a self,
                session_id: SessionId,
                sample: Vec<u8>,
            ) -> DictionaryFuture<'a, ()> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.inner.train_if_ready(session_id, sample)
            }

            fn wants_samples(&self, session_id: SessionId) -> bool {
                self.inner.wants_samples(session_id)
            }

            fn evict_session<'a>(&'a self, session_id: SessionId) -> DictionaryFuture<'a, ()> {
                self.inner.evict_session(session_id)
            }
        }

        fn make_patch_frame(stream_id: StreamId, sequence: u64, n: usize) -> Frame {
            let patch = crate::domain::entities::frame::FramePatch::set(
                pjson_rs_domain::value_objects::JsonPath::new(format!("$.items[{n}]")).unwrap(),
                JsonData::Integer(n as i64),
            );
            Frame::patch(
                stream_id,
                sequence,
                pjson_rs_domain::value_objects::Priority::HIGH,
                vec![patch],
            )
            .unwrap()
        }

        #[tokio::test]
        async fn test_train_from_frames_records_each_payload() {
            let store = Arc::new(CountingDictionaryStore::new());
            let handler = SessionCommandHandler::new(
                Arc::new(MockRepository::new()),
                Arc::new(NoopEventPublisher),
                store.clone(),
                Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new()),
            );

            let session_id = SessionId::new();
            let stream_id = StreamId::new();
            let frames: Vec<Frame> = (0..5)
                .map(|i| make_patch_frame(stream_id, i as u64, i))
                .collect();

            handler.train_from_frames(session_id, &frames).await;

            assert_eq!(
                store.call_count(),
                5,
                "every accepted frame must feed train_if_ready"
            );
        }

        #[tokio::test]
        async fn test_train_from_frames_stops_at_the_first_failure() {
            let store = Arc::new(FailingTrainingStore::default());
            let handler = SessionCommandHandler::new(
                Arc::new(MockRepository::new()),
                Arc::new(NoopEventPublisher),
                store.clone(),
                Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new()),
            );
            let stream_id = StreamId::new();
            let frames: Vec<Frame> = (0..3)
                .map(|i| make_patch_frame(stream_id, i as u64, i))
                .collect();

            handler.train_from_frames(SessionId::new(), &frames).await;

            assert_eq!(store.0.load(Ordering::SeqCst), 1);
        }

        #[derive(Default)]
        struct FailingTrainingStore(AtomicUsize);

        impl DictionaryStore for FailingTrainingStore {
            fn get_dictionary<'a>(
                &'a self,
                _: SessionId,
            ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
                Box::pin(async { Ok(None) })
            }

            fn train_if_ready<'a>(&'a self, _: SessionId, _: Vec<u8>) -> DictionaryFuture<'a, ()> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {
                    Err(crate::domain::DomainError::Logic(
                        "broken store".to_string(),
                    ))
                })
            }

            fn wants_samples(&self, _: SessionId) -> bool {
                true
            }

            fn evict_session<'a>(&'a self, _: SessionId) -> DictionaryFuture<'a, ()> {
                Box::pin(async { Ok(()) })
            }
        }

        #[tokio::test]
        async fn test_train_from_frames_fires_dictionary_after_threshold() {
            let store = Arc::new(InMemoryDictionaryStore::new(
                Arc::new(CompressionBombDetector::default()),
                64 * 1024,
            ));
            let handler = SessionCommandHandler::new(
                Arc::new(MockRepository::new()),
                Arc::new(NoopEventPublisher),
                store.clone(),
                Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new()),
            );

            let session_id = SessionId::new();
            let stream_id = StreamId::new();
            let frames: Vec<Frame> = (0..N_TRAIN)
                .map(|i| make_patch_frame(stream_id, i as u64, i))
                .collect();

            handler.train_from_frames(session_id, &frames).await;

            let dict = store.get_dictionary(session_id).await.unwrap();
            assert!(
                dict.is_some(),
                "dictionary must be trained once N_TRAIN frame payloads have been ingested"
            );
        }
    }

    #[tokio::test]
    async fn test_generate_frames_persists_into_frame_store() {
        use crate::domain::ports::FrameStoreGat;
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let frame_store = Arc::new(InMemoryFrameStore::new());

        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(crate::domain::ports::NoopDictionaryStore),
            frame_store.clone(),
        );

        // Bring up an active session with one stream.
        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"items": [1, 2, 3, 4]}).into(),
                config: None,
            })
            .await
            .unwrap();

        // Frames can only be produced from a streaming stream.
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // GenerateFrames must (a) return the frames and (b) leave them in the
        // frame store so the GET endpoint can find them.
        let frames = handler
            .handle(GenerateFramesCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: std::num::NonZeroUsize::new(8).unwrap(),
            })
            .await
            .unwrap();

        assert!(
            !frames.is_empty(),
            "command must produce at least one frame"
        );

        let page = frame_store
            .get_frames(stream_id, None, None, None)
            .await
            .unwrap();
        assert_eq!(
            page.frames.len(),
            frames.len(),
            "every frame returned by the command must be persisted",
        );
        assert_eq!(page.total_matching, frames.len());
    }

    #[tokio::test]
    async fn test_generate_frames_publishes_events_before_frame_store_failure() {
        // Regression test: generate_stream_frames_atomic drains the
        // session's event buffer inside its lock, so once it returns there
        // is no buffer left to recover those events from. The handler must
        // publish them before any later fallible step (append_frames) can
        // discard them on error.
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(TrackingEventPublisher::new());
        let frame_store = Arc::new(FailingFrameStore);

        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher.clone(),
            Arc::new(crate::domain::ports::NoopDictionaryStore),
            frame_store,
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"items": [1, 2, 3, 4]}).into(),
                config: None,
            })
            .await
            .unwrap();

        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // Every event published above (SessionActivated, StreamCreated,
        // StreamStarted) is irrelevant to this assertion; only what happens
        // from here matters.
        let events_before = event_publisher.published_events().len();

        let result = handler
            .handle(GenerateFramesCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: std::num::NonZeroUsize::new(8).unwrap(),
            })
            .await;

        assert!(
            result.is_err(),
            "FailingFrameStore must cause the command to fail"
        );

        let events_after = event_publisher.published_events().len();
        assert!(
            events_after > events_before,
            "FramesBatched must be published even though append_frames failed \
             (was {events_before}, now {events_after})"
        );
    }

    #[tokio::test]
    async fn test_create_stream_rejects_null_source_data_before_session_lookup() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        // A nonexistent session id proves validation runs before load_session
        // — otherwise this would fail with `ApplicationError::NotFound`.
        let result = handler
            .handle(CreateStreamCommand {
                session_id: SessionId::new().into(),
                source_data: serde_json::Value::Null.into(),
                config: None,
            })
            .await;

        assert_matches!(result, Err(ApplicationError::Validation(_)));
    }

    #[tokio::test]
    async fn test_generate_frames_rejects_max_frames_over_limit() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let result = handler
            .handle(GenerateFramesCommand {
                session_id: SessionId::new().into(),
                stream_id: StreamId::new().into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: std::num::NonZeroUsize::new(MAX_FRAMES_PER_REQUEST + 1).unwrap(),
            })
            .await;

        assert_matches!(result, Err(ApplicationError::Validation(_)));
    }

    #[tokio::test]
    async fn test_batch_generate_frames_persists_into_frame_store() {
        use crate::domain::ports::FrameStoreGat;
        use crate::infrastructure::adapters::InMemoryFrameStore;

        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let frame_store = Arc::new(InMemoryFrameStore::new());

        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher,
            Arc::new(crate::domain::ports::NoopDictionaryStore),
            frame_store.clone(),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"items": [1, 2, 3, 4]}).into(),
                config: None,
            })
            .await
            .unwrap();

        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // BatchGenerateFrames must (a) route through the atomic repository
        // call (#477) and (b) leave the frames in the frame store so the GET
        // endpoint can find them.
        let frames = handler
            .handle(BatchGenerateFramesCommand {
                session_id: session_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: 8,
            })
            .await
            .unwrap();

        assert!(
            !frames.is_empty(),
            "command must produce at least one frame"
        );

        let page = frame_store
            .get_frames(stream_id, None, None, None)
            .await
            .unwrap();
        assert_eq!(
            page.frames.len(),
            frames.len(),
            "every frame returned by the command must be persisted",
        );
    }

    #[tokio::test]
    async fn test_batch_generate_frames_session_not_found() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let result = handler
            .handle(BatchGenerateFramesCommand {
                session_id: SessionId::new().into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: 8,
            })
            .await;

        assert_matches!(result, Err(ApplicationError::NotFound(_)));
    }

    #[tokio::test]
    async fn test_batch_generate_frames_no_streaming_streams_returns_empty() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"a": 1}).into(),
                config: None,
            })
            .await
            .unwrap();
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();
        handler
            .handle(CompleteStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
                checksum: None,
            })
            .await
            .unwrap();

        // No Streaming streams left — the command must succeed with an empty
        // result, not error.
        let frames = handler
            .handle(BatchGenerateFramesCommand {
                session_id: session_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: 8,
            })
            .await
            .unwrap();

        assert!(frames.is_empty());
    }

    /// Regression test for #498: `BatchGenerateFramesCommand::priority_threshold`
    /// must actually filter which patches are emitted, not be silently
    /// replaced by a hardcoded `Priority::BACKGROUND` inside
    /// `batch_generate_frames_atomic`. `"logs"` is heuristically classified
    /// `BACKGROUND` (see `services::priority`), so a `HIGH` threshold must
    /// drop it entirely.
    #[tokio::test]
    async fn test_batch_generate_frames_priority_threshold_filters_low_priority_patches() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"logs": "background noise"}).into(),
                config: None,
            })
            .await
            .unwrap();
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        let frames = handler
            .handle(BatchGenerateFramesCommand {
                session_id: session_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(
                    crate::domain::value_objects::Priority::HIGH.value(),
                )
                .unwrap(),
                max_frames: 8,
            })
            .await
            .unwrap();

        assert!(
            frames.is_empty(),
            "a HIGH priority_threshold must filter out the BACKGROUND-priority \
             `logs` patch instead of falling back to Priority::BACKGROUND"
        );
    }

    #[tokio::test]
    async fn test_batch_generate_frames_max_frames_zero_returns_empty() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"a": 1}).into(),
                config: None,
            })
            .await
            .unwrap();
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        // `BatchGenerateFramesCommand::max_frames` is deliberately left
        // unvalidated (#438) — zero is accepted and truncates to nothing
        // rather than being rejected.
        let frames = handler
            .handle(BatchGenerateFramesCommand {
                session_id: session_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: 0,
            })
            .await
            .unwrap();

        assert!(frames.is_empty());
    }

    /// Regression test: a session already closed by the time
    /// `BatchGenerateFramesCommand` reaches `batch_generate_frames_atomic`
    /// must surface as `ApplicationError::Domain(InvalidSessionState)`, not
    /// `NotFound` — the session still exists, it is just no longer active.
    /// This is the same outcome a `CloseSessionCommand` racing ahead of a
    /// concurrent `BatchGenerateFramesCommand` on the same session would
    /// produce.
    #[tokio::test]
    async fn test_batch_generate_frames_closed_session_returns_domain_error() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        handler
            .handle(CloseSessionCommand {
                session_id: session_id.into(),
            })
            .await
            .unwrap();

        let result = handler
            .handle(BatchGenerateFramesCommand {
                session_id: session_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: 8,
            })
            .await;

        assert_matches!(
            result,
            Err(ApplicationError::Domain(
                crate::domain::DomainError::InvalidSessionState(_)
            ))
        );
    }

    /// Regression test for #477: `BatchGenerateFramesCommand` must not lose
    /// `SessionStats` updates to a concurrent atomic command on the same
    /// session, the way the old `find_session` + mutate + `save_session`
    /// path could. Routing through `batch_generate_frames_atomic` means both
    /// commands now share the same per-session lock as every other
    /// `*_atomic` method.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_batch_generate_frames_concurrent_with_complete_stream_loses_no_update() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(NoopEventPublisher);
        let handler = Arc::new(SessionCommandHandler::new(
            repository,
            event_publisher,
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        ));

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        // `frame_stream_id` stays active for the whole test so every
        // concurrent batch call has data to draw from, regardless of
        // ordering relative to `complete_stream_id`'s completion —
        // `create_priority_frames` skips inactive streams, so completing the
        // *only* stream mid-race would make batch calls racing after it
        // legitimately (not due to a lost update) return zero frames.
        let frame_stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"a": 1, "b": 2}).into(),
                config: None,
            })
            .await
            .unwrap();
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: frame_stream_id.into(),
            })
            .await
            .unwrap();

        let complete_stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"c": 3}).into(),
                config: None,
            })
            .await
            .unwrap();
        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: complete_stream_id.into(),
            })
            .await
            .unwrap();

        const N: usize = 25;
        let barrier = Arc::new(tokio::sync::Barrier::new(N + 1));

        let mut handles = Vec::with_capacity(N + 1);
        for _ in 0..N {
            let handler = Arc::clone(&handler);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                handler
                    .handle(BatchGenerateFramesCommand {
                        session_id: session_id.into(),
                        priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                        max_frames: 2,
                    })
                    .await
                    .unwrap()
            }));
        }
        {
            let handler = Arc::clone(&handler);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                handler
                    .handle(CompleteStreamCommand {
                        session_id: session_id.into(),
                        stream_id: complete_stream_id.into(),
                        checksum: None,
                    })
                    .await
                    .unwrap();
                vec![]
            }));
        }

        let mut total_frames = 0usize;
        for handle in handles {
            total_frames += handle.await.unwrap().len();
        }
        assert_eq!(total_frames, N * 2);

        let session = handler
            .repository
            .find_session(session_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(session.stats().total_frames, (N * 2) as u64);
        assert_eq!(session.stats().completed_streams, 1);
    }

    /// Regression test for #466: `save_and_publish` must drain
    /// `pending_events` before persisting the session, so a later command on
    /// the same session neither finds stale events still queued in the
    /// persisted copy nor republishes an earlier command's events.
    #[tokio::test]
    async fn test_save_and_publish_does_not_leak_pending_events_across_commands() {
        let repository = Arc::new(MockRepository::new());
        let event_publisher = Arc::new(RecordingEventPublisher::new());
        let handler = SessionCommandHandler::new(
            repository.clone(),
            event_publisher.clone(),
            Arc::new(NoopDictionaryStore),
            Arc::new(InMemoryFrameStore::new()),
        );

        let session_id = handler
            .handle(CreateSessionCommand {
                config: SessionConfig::default(),
                client: ClientInfo::default(),
            })
            .await
            .unwrap();

        let after_create_session = repository.find_session(session_id).await.unwrap().unwrap();
        assert!(
            after_create_session.pending_events().is_empty(),
            "persisted session must not carry undrained events after CreateSessionCommand"
        );

        let stream_id = handler
            .handle(CreateStreamCommand {
                session_id: session_id.into(),
                source_data: serde_json::json!({"test": "data"}).into(),
                config: None,
            })
            .await
            .unwrap();

        let after_create_stream = repository.find_session(session_id).await.unwrap().unwrap();
        assert!(
            after_create_stream.pending_events().is_empty(),
            "persisted session must not carry undrained events after CreateStreamCommand"
        );

        handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
            })
            .await
            .unwrap();

        let after_start_stream = repository.find_session(session_id).await.unwrap().unwrap();
        assert!(
            after_start_stream.pending_events().is_empty(),
            "persisted session must not carry undrained events after StartStreamCommand"
        );

        let batches = event_publisher.batches();
        assert_eq!(
            batches.len(),
            3,
            "each command's save_and_publish call must publish exactly one batch"
        );
        let (create_session_events, create_stream_events, start_stream_events) =
            (&batches[0], &batches[1], &batches[2]);

        // Without the fix, each persisted clone still carried its
        // predecessor's undrained events, so every later batch grew to
        // include every earlier command's events too.
        assert_eq!(
            create_session_events.len(),
            1,
            "CreateSessionCommand must publish only its own SessionActivated event"
        );
        assert_eq!(
            create_stream_events.len(),
            1,
            "CreateStreamCommand must publish only its own StreamCreated event, not a republish of CreateSessionCommand's"
        );
        assert_eq!(
            start_stream_events.len(),
            1,
            "StartStreamCommand must publish only its own StreamStarted event, not a republish of earlier commands'"
        );

        for event in create_stream_events {
            assert!(
                !create_session_events.contains(event),
                "CreateStreamCommand republished an event from CreateSessionCommand: {event:?}"
            );
        }
        for event in start_stream_events {
            assert!(
                !create_session_events.contains(event) && !create_stream_events.contains(event),
                "StartStreamCommand republished an earlier command's event: {event:?}"
            );
        }
    }
}
