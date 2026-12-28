//! Command handlers implementing business use cases

#[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
use crate::domain::events::SessionState;
use crate::{
    application::{
        ApplicationError, ApplicationResult, commands::*, handlers::CommandHandlerGat,
        lookup_error, offload,
    },
    domain::{
        DomainError,
        aggregates::{
            CompleteRejected, DeliveryEpoch, StreamDelivery, StreamSession,
            delivery::DELIVERY_WALL_LIMIT,
        },
        config::limits::MAX_FRAMES_PER_REQUEST,
        entities::{Frame, SourceDocument, stream::StreamConfig},
        events::DomainEvent,
        ports::{DictionaryStore, EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
        value_objects::{Priority, SessionId, StreamId},
    },
};
#[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
use parking_lot::Mutex;
#[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
use std::collections::HashSet;
use std::convert::Infallible;
#[cfg(any(
    feature = "http-server",
    all(feature = "compression", not(target_arch = "wasm32"))
))]
use std::mem::DropGuard;
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;
use std::time::Duration;
#[cfg(feature = "http-server")]
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::Instrument;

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
    /// Bounds the source documents traversed on the blocking pool.
    document_permits: Arc<Semaphore>,
    /// Bounds the batches training dictionaries in the background.
    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    training_permits: Arc<Semaphore>,
    /// The sessions training now: one batch each, so that no session takes
    /// every permit.
    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    training_sessions: Arc<Mutex<HashSet<SessionId>>>,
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

impl<R, P, F> Clone for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + 'static,
    P: EventPublisherGat + 'static,
    F: FrameStoreGat + 'static,
{
    fn clone(&self) -> Self {
        Self {
            repository: self.repository.clone(),
            event_publisher: self.event_publisher.clone(),
            dictionary_store: self.dictionary_store.clone(),
            frame_store: self.frame_store.clone(),
            document_permits: self.document_permits.clone(),
            #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
            training_permits: self.training_permits.clone(),
            #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
            training_sessions: self.training_sessions.clone(),
        }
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
            document_permits: offload::default_permits(),
            #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
            training_permits: offload::default_permits(),
            #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
            training_sessions: Arc::default(),
        }
    }

    /// Run `encode` on the frames of a response, off the async worker when they
    /// are large. `encode` owns the frames, so they are released there too, and
    /// a caller that gives up before it started releases them off the worker.
    #[cfg(feature = "http-server")]
    pub(crate) async fn encode_frames<T: Send + 'static>(
        &self,
        frames: Vec<Frame>,
        encode: impl FnOnce(Vec<Frame>) -> T + Send + 'static,
    ) -> T {
        let large = offload::are_frames_large(&frames);
        run_consuming(&self.document_permits, large, frames, encode).await
    }

    /// Train the session dictionary on `frames` in a task of its own, so that
    /// the response of a committed delivery does not wait for it.
    ///
    /// The batch is skipped while this session is training another one, or
    /// with every training permit taken, which bounds both the tasks and the
    /// frames they hold.
    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    fn spawn_training(&self, session_id: SessionId, frames: &[Frame]) {
        if !self.dictionary_store.wants_samples(session_id) {
            return;
        }
        if !self.training_sessions.lock().insert(session_id) {
            tracing::debug!(%session_id, "dictionary training skipped: already training");
            return;
        }
        let claim = DropGuard::new(Arc::clone(&self.training_sessions), move |sessions| {
            sessions.lock().remove(&session_id);
        });
        let Ok(permit) = Arc::clone(&self.training_permits).try_acquire_owned() else {
            tracing::debug!(%session_id, "dictionary training skipped: no free permit");
            return;
        };
        let handler = self.clone();
        let frames = frames.to_vec();
        let training = async move {
            handler.train_from_frames(session_id, &frames).await;
            // The response may be gone, leaving these as the last handles.
            let large = offload::are_frames_large(&frames);
            offload::run_bounded(&handler.document_permits, large, move || drop(frames)).await;
            handler.evict_dictionary_if_ended(session_id).await;
            // Before the permit, so that a free permit implies a free session.
            drop(claim);
            drop(permit);
        };
        tokio::spawn(training.in_current_span());
    }

    /// A session may end while its training runs, after its dictionary was
    /// already evicted: evict what the training has stored since.
    #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
    async fn evict_dictionary_if_ended(&self, session_id: SessionId) {
        match self.repository.session_state(session_id).await {
            Ok(Some(SessionState::Active)) => {}
            Ok(_) => self.evict_dictionary(session_id).await,
            Err(error) => {
                tracing::warn!(%session_id, %error, "failed to look up a trained session");
            }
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
            let large = offload::are_frames_large([frame]);
            let sample = frame.clone();
            let encoded = offload::run_bounded(&self.document_permits, large, move || {
                serde_json::to_vec(sample.body())
            })
            .await;
            let Ok(bytes) = encoded else {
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
            // Many small bodies must not add up to one long step of the worker.
            tokio::task::yield_now().await;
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
        match self.repository.session_stream_ids(session_id).await {
            Ok(stream_ids) => {
                for stream_id in stream_ids {
                    self.delete_frames(stream_id).await;
                }
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "failed to list frames of a closed session");
            }
        }
    }

    /// Claim the delivery and store its frames. Everything the claimed stream
    /// has stored so far is left over from an abandoned delivery, so it is
    /// purged first.
    async fn stage_delivery(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: NonZeroUsize,
    ) -> ApplicationResult<StreamDelivery> {
        let delivery = self
            .repository
            .begin_stream_delivery_atomic(session_id, stream_id, priority_threshold, max_frames)
            .await
            .map_err(lookup_error(session_id, Some(stream_id)))?;

        let mut stored = self.frame_store.delete_frames_for_stream(stream_id).await;
        if stored.is_ok() {
            stored = self
                .frame_store
                .append_frames(stream_id, delivery.frames().to_vec())
                .await;
        }
        if let Err(error) = stored {
            self.release_claim(session_id, stream_id, delivery.epoch())
                .await;
            return Err(ApplicationError::Domain(error));
        }
        Ok(delivery)
    }

    /// Best effort: an unreleased claim expires by itself.
    async fn release_claim(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        epoch: DeliveryEpoch,
    ) {
        if let Err(error) = self
            .repository
            .abandon_stream_delivery_atomic(session_id, stream_id, epoch)
            .await
        {
            tracing::warn!(%stream_id, %error, "failed to release a delivery claim");
        }
    }

    /// Store, then commit: the frames are stored before the stream completes.
    async fn deliver(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: NonZeroUsize,
    ) -> ApplicationResult<Vec<Frame>> {
        // On expiry the store may or may not hold the frames, so neither delete
        // nor release: the claim expires and the next delivery purges.
        let delivery = tokio::time::timeout(
            DELIVERY_WALL_LIMIT,
            self.stage_delivery(session_id, stream_id, priority_threshold, max_frames),
        )
        .await
        .map_err(|_| ApplicationError::Logic("frame delivery timed out".to_string()))??;

        let epoch = delivery.epoch();
        // An `Err` leaves the outcome unknown, so the frames and the claim stay.
        let outcome = self
            .repository
            .complete_stream_delivery_atomic(session_id, delivery)
            .await
            .map_err(ApplicationError::Domain)?;
        let (frames, events) = match outcome {
            Ok(committed) => committed,
            Err(rejected) => {
                if rejected == CompleteRejected::StreamNotDeliverable {
                    self.discard_delivery(session_id, stream_id, epoch).await;
                }
                return Err(ApplicationError::Conflict(format!(
                    "Stream {stream_id}: {rejected}"
                )));
            }
        };

        if let Err(error) = self.dispatch_events(events).await {
            tracing::warn!(%stream_id, %error, "failed to publish events");
        }

        // WebSocket frame production runs through a disjoint session model
        // (`infrastructure/websocket`) and does not increment this counter, so
        // `pjs_frames_total` reflects HTTP throughput only — see #239.
        #[cfg(feature = "metrics")]
        metrics::counter!("pjs_frames_total").increment(frames.len() as u64);

        // Feed accepted frame payloads into the per-session training corpus
        // so the dictionary endpoint becomes reachable end-to-end.
        #[cfg(all(feature = "compression", not(target_arch = "wasm32")))]
        self.spawn_training(session_id, &frames);

        Ok(frames)
    }

    /// Remove the stored frames of a rejected delivery, releasing its claim only
    /// once they are gone.
    async fn discard_delivery(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        epoch: DeliveryEpoch,
    ) {
        match self.frame_store.delete_frames_for_stream(stream_id).await {
            Ok(()) => self.release_claim(session_id, stream_id, epoch).await,
            Err(error) => {
                tracing::warn!(%stream_id, %error, "failed to delete the frames of a delivery");
            }
        }
    }

    async fn evict_dictionary(&self, session_id: SessionId) {
        if let Err(error) = self.dictionary_store.evict_session(session_id).await {
            tracing::warn!(%session_id, %error, "failed to evict the session dictionary");
        }
    }

    /// Persist a mutated session and publish its accumulated domain events.
    ///
    /// A new session that the repository has no room for takes precedence over
    /// ended sessions still in their grace period: they are evicted and the
    /// save is tried once more.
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
        F: FrameStoreGat + Send + Sync,
    {
        let events: Vec<_> = session.take_events().into_iter().collect();
        let mut saved = self.repository.save_session(session.clone()).await;
        if matches!(saved, Err(DomainError::ResourceExhausted(_))) {
            self.evict_ended_sessions(Duration::ZERO).await?;
            saved = self.repository.save_session(session.clone()).await;
        }
        saved.map_err(ApplicationError::Domain)?;
        self.dispatch_events(events).await
    }
}

impl<R, P, F> SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    /// Remove every session that ended (closed or expired) at least `grace`
    /// ago, with its stored frames and dictionary state, and return how many
    /// were removed.
    ///
    /// Sessions with a delivery in flight stay. A failure to delete what
    /// another store holds is logged and does not stop the eviction. The HTTP
    /// state runs this periodically; other hosts call it themselves.
    ///
    /// Inside a Tokio runtime the eviction runs in its own task, so it
    /// finishes even when the caller drops the returned future.
    ///
    /// Eviction publishes no domain events, neither for a session nor for its
    /// streams.
    ///
    /// # Errors
    ///
    /// [`ApplicationError::Domain`] when the repository fails, and
    /// [`ApplicationError::Logic`] when the eviction task panics.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::application::handlers::command_handlers::SessionCommandHandler;
    /// use pjson_rs::domain::ports::NoopDictionaryStore;
    /// use pjson_rs::infrastructure::adapters::{
    ///     GatInMemoryStreamRepository, InMemoryEventPublisher, InMemoryFrameStore,
    /// };
    /// use std::{sync::Arc, time::Duration};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let handler = SessionCommandHandler::new(
    ///     Arc::new(GatInMemoryStreamRepository::new()),
    ///     Arc::new(InMemoryEventPublisher::new()),
    ///     Arc::new(NoopDictionaryStore),
    ///     Arc::new(InMemoryFrameStore::new()),
    /// );
    /// assert_eq!(handler.evict_ended_sessions(Duration::ZERO).await?, 0);
    /// # Ok::<(), pjson_rs::application::ApplicationError>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn evict_ended_sessions(&self, grace: Duration) -> ApplicationResult<usize> {
        // A dropped caller must not orphan the frames of an evicted session.
        self.run_detached(|handler| async move { handler.evict_and_purge(grace).await })
            .await
    }

    /// Run `work` on a clone of this handler in its own task, so it finishes
    /// even when the returned future is dropped; inline without a Tokio runtime.
    async fn run_detached<T, W>(&self, work: impl FnOnce(Self) -> W) -> ApplicationResult<T>
    where
        T: Send + 'static,
        W: Future<Output = ApplicationResult<T>> + Send + 'static,
    {
        let work = work(self.clone());
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime
                .spawn(work.in_current_span())
                .await
                .map_err(|error| {
                    ApplicationError::Logic(format!("detached command failed: {error}"))
                })?,
            Err(_) => work.await,
        }
    }

    /// Create a stream from an encoded request of `encoded_len` bytes that
    /// `read` decodes into the command.
    ///
    /// A large request is decoded and measured in one job on the blocking pool
    /// under a share of the handler's document permits that grows with the
    /// memory it may decode to, held until the stream is stored: neither the
    /// number of decoded documents waiting at once nor their memory grows with
    /// the number of callers, which a transport that decodes
    /// first and then handles a [`CreateStreamCommand`] cannot promise. Dropping
    /// the future while it waits for a permit discards the request; afterwards
    /// the creation finishes on its own.
    ///
    /// The inner error is the one `read` returned.
    ///
    /// # Errors
    ///
    /// Those of handling a [`CreateStreamCommand`].
    #[cfg(feature = "http-server")]
    pub(crate) async fn create_stream_encoded<E, D>(
        &self,
        encoded_len: usize,
        read: D,
    ) -> ApplicationResult<Result<StreamId, E>>
    where
        E: Send + 'static,
        D: FnOnce() -> Result<CreateStreamCommand, E> + Send + 'static,
    {
        self.create_stream_read_by(offload::decoding_permits(encoded_len), read)
            .await
    }

    async fn create_stream_read_by<E, D>(
        &self,
        permits: Option<NonZeroU32>,
        read: D,
    ) -> ApplicationResult<Result<StreamId, E>>
    where
        E: Send + 'static,
        D: FnOnce() -> Result<CreateStreamCommand, E> + Send + 'static,
    {
        // Waited for by the caller's own future, so a dropped caller leaves
        // nothing queued behind it.
        let permit = offload::permits_for(&self.document_permits, permits).await;
        // A dropped caller must not orphan the frames of a stream retired to
        // make room.
        self.run_detached(|handler| async move {
            let (read, permit) =
                offload::run_permitted(permit, move || read().map(MeasuredStream::try_from)).await;
            match read {
                Ok(stream) => {
                    let stream_id = handler.store_stream(stream?, permit).await?;
                    Ok(Ok(stream_id))
                }
                Err(rejected) => Ok(Err(rejected)),
            }
        })
        .await
    }

    async fn store_stream(
        &self,
        stream: MeasuredStream,
        permit: Option<OwnedSemaphorePermit>,
    ) -> ApplicationResult<StreamId> {
        let MeasuredStream {
            session_id,
            document,
            config,
        } = stream;

        let created = self
            .create_stream_evicting(session_id, &document, config)
            .await;
        let (stream_id, events) = match created {
            Ok(created) => created,
            Err(error) => {
                // Last handle on the refused document: release it under its own permit.
                offload::run_permitted(permit, move || drop(document)).await;
                return Err(error);
            }
        };
        drop((document, permit));

        self.dispatch_events(events).await?;

        Ok(stream_id)
    }

    /// Create the stream, once more after evicting ended sessions when the
    /// repository has no room.
    async fn create_stream_evicting(
        &self,
        session_id: SessionId,
        document: &SourceDocument,
        config: Option<StreamConfig>,
    ) -> ApplicationResult<(StreamId, Vec<DomainEvent>)> {
        // Atomic per-session read-modify-write (#457): a plain load +
        // mutate + save cycle can race under a concurrent mutation of
        // the same session (e.g. a completion) and silently drop one
        // side's update to SessionStats.
        let mut created = self
            .repository
            .create_stream_atomic(session_id, document.clone(), config.clone())
            .await;
        if matches!(created, Err(DomainError::ResourceExhausted(_))) {
            self.evict_ended_sessions(Duration::ZERO).await?;
            created = self
                .repository
                .create_stream_atomic(session_id, document.clone(), config)
                .await;
        }
        created.map_err(lookup_error(session_id, None))
    }

    async fn evict_and_purge(&self, grace: Duration) -> ApplicationResult<usize> {
        let evicted = self
            .repository
            .evict_ended_sessions(grace)
            .await
            .map_err(ApplicationError::Domain)?;
        for session in &evicted {
            for &stream_id in &session.stream_ids {
                self.delete_frames(stream_id).await;
            }
            self.evict_dictionary(session.session_id).await;
        }
        Ok(evicted.len())
    }
}

/// A validated stream creation whose document has been measured.
struct MeasuredStream {
    session_id: SessionId,
    document: SourceDocument,
    config: Option<StreamConfig>,
}

impl TryFrom<CreateStreamCommand> for MeasuredStream {
    type Error = ApplicationError;

    fn try_from(command: CreateStreamCommand) -> ApplicationResult<Self> {
        CommandValidator::validate_create_stream(&command)
            .map_err(|errors| ApplicationError::Validation(errors.join("; ")))?;
        Ok(Self {
            session_id: command.session_id.into(),
            document: SourceDocument::from(command.source_data),
            config: command.config,
        })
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
        let mut session = StreamSession::new(command.config).with_owner(command.owner);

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
        let permits = offload::is_large(&command.source_data).then_some(NonZeroU32::MIN);
        let Ok(stream_id) = self
            .create_stream_read_by(permits, move || Ok::<_, Infallible>(command))
            .await?;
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
        let (session_id, stream_id) = (command.session_id.into(), command.stream_id.into());
        let events = self
            .repository
            .start_stream_atomic(session_id, stream_id)
            .await
            .map_err(lookup_error(session_id, Some(stream_id)))?;

        self.dispatch_events(events).await?;

        Ok(())
    }
}

/// Cancels a stream.
///
/// Inside a Tokio runtime the command runs in its own task, so what follows the
/// commit happens even when the caller drops the returned future.
impl<R, P, F> CommandHandlerGat<CancelStreamCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: CancelStreamCommand) -> ApplicationResult<Self::Response> {
        self.run_detached(|handler| async move {
            // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
            let (session_id, stream_id) = (command.session_id.into(), command.stream_id.into());
            let events = handler
                .repository
                .cancel_stream_atomic(session_id, stream_id)
                .await
                .map_err(lookup_error(session_id, Some(stream_id)))?;

            handler.dispatch_events(events).await
        })
        .await
    }
}

/// Delivers a stream's frames: they are stored before the stream completes.
///
/// The delivery runs in its own task, so it finishes even when the caller drops
/// the returned future; handling therefore needs a Tokio runtime and fails with
/// [`ApplicationError::Logic`] without one. While a delivery is in flight, a
/// second one for the same stream is a conflict.
///
/// With the `compression` feature the frames also train the session dictionary,
/// in a further task the response does not wait for: the dictionary can appear
/// after the frames are returned, and a batch is skipped while too many are
/// already training.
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

        let priority = command
            .priority_threshold
            .try_into()
            .map_err(ApplicationError::Domain)?;
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|error| ApplicationError::Logic(error.to_string()))?;

        let handler = self.clone();
        let task = runtime.spawn(async move {
            handler
                .deliver(
                    command.session_id.into(),
                    command.stream_id.into(),
                    priority,
                    command.max_frames,
                )
                .await
        });
        task.await
            .map_err(|error| ApplicationError::Logic(format!("frame delivery failed: {error}")))?
    }
}

/// Closes a session and drops the frames and dictionary it holds.
///
/// Inside a Tokio runtime the command runs in its own task, so what follows the
/// commit happens even when the caller drops the returned future.
impl<R, P, F> CommandHandlerGat<CloseSessionCommand> for SessionCommandHandler<R, P, F>
where
    R: StreamRepositoryGat + Send + Sync,
    P: EventPublisherGat + Send + Sync,
    F: FrameStoreGat + Send + Sync,
{
    type Response = ();

    async fn handle(&self, command: CloseSessionCommand) -> ApplicationResult<Self::Response> {
        self.run_detached(|handler| async move {
            // Atomic per-session read-modify-write (#457): see CreateStreamCommand.
            let session_id = command.session_id.into();
            let events = handler
                .repository
                .close_session_atomic(session_id)
                .await
                .map_err(lookup_error(session_id, None))?;

            handler.delete_session_frames(session_id).await;
            handler.evict_dictionary(session_id).await;

            handler.dispatch_events(events).await
        })
        .await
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

/// [`offload::run_bounded`] for a job that consumes `input`: a large one is
/// released on the blocking pool also when this future is dropped while it
/// waits for a permit, as by a client that disconnects.
#[cfg(feature = "http-server")]
async fn run_consuming<I, T>(
    permits: &Arc<Semaphore>,
    large: bool,
    input: I,
    work: impl FnOnce(I) -> T + Send + 'static,
) -> T
where
    I: Send + 'static,
    T: Send + 'static,
{
    let input = DropGuard::new(input, move |input| {
        if large && let Ok(runtime) = Handle::try_current() {
            runtime.spawn_blocking(move || drop(input));
        }
    });
    let permit = offload::permit_for(permits, large).await;
    // The job must not own the guard: tokio 1.53 drops a job refused at shutdown
    // under the blocking pool lock, which `spawn_blocking` takes again.
    let input = DropGuard::dismiss(input);
    offload::run_permitted(permit, move || work(input)).await.0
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
    use std::time::Instant;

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

    /// Frame store whose deletions wait for a permit and are counted.
    struct SlowDeleteFrameStore {
        permits: tokio::sync::Semaphore,
        deleted: std::sync::atomic::AtomicUsize,
    }

    impl FrameStoreGat for SlowDeleteFrameStore {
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

        async fn delete_frames_for_stream(&self, _: StreamId) -> crate::domain::DomainResult<()> {
            self.permits.acquire().await.unwrap().forget();
            self.deleted
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    #[cfg(feature = "http-server")]
    #[tokio::test]
    async fn an_abandoned_wait_releases_a_large_input_off_the_worker() {
        struct Probe(std::sync::mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Probe {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }
        let worker = std::thread::current().id();
        let no_permits = Arc::new(Semaphore::new(0));

        for (large, released_on_worker) in [(true, false), (false, true)] {
            let (sender, released) = std::sync::mpsc::channel();
            let probe = Probe(sender);
            {
                let mut run = std::pin::pin!(run_consuming(&no_permits, large, probe, drop));
                // A large input waits for a permit and is abandoned there.
                assert_eq!(futures::poll!(run.as_mut()).is_pending(), large);
            }
            let thread = released.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(thread == worker, released_on_worker, "large: {large}");
        }
    }

    /// Regression test for #1056: with the only blocking thread busy, a large
    /// refused document cannot be released, and the refusal waits for it.
    #[test]
    fn test_a_large_refused_document_is_released_on_the_blocking_pool() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let handler = handler_over(
                Arc::new(MockRepository::new()),
                Arc::new(InMemoryFrameStore::new()),
            );
            let (open, gate) = std::sync::mpsc::channel::<()>();
            let busy = tokio::task::spawn_blocking(move || gate.recv());

            for (items, inline) in [(10, true), (2_000, false)] {
                let data = JsonData::array(vec![JsonData::integer(1); items]);
                let large = offload::is_large(&data);
                let permit = offload::permit_for(&handler.document_permits, large).await;
                let stream = MeasuredStream {
                    session_id: SessionId::new(),
                    document: data.into(),
                    config: None,
                };
                let mut refused = std::pin::pin!(handler.store_stream(stream, permit));

                let first = futures::poll!(refused.as_mut());

                assert_eq!(first.is_ready(), inline, "{items} items");
                if !inline {
                    open.send(()).unwrap();
                    assert_matches!(refused.await, Err(ApplicationError::NotFound(_)));
                }
            }
            busy.await.unwrap().unwrap();
        });
    }

    #[tokio::test]
    async fn test_frames_of_a_retired_stream_are_deleted_after_the_create_is_dropped() {
        let repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        // Charged for 120 MiB each while unfinished and 60 MiB once finished; the
        // memory is reserved and never touched.
        let large = || JsonData::String(String::with_capacity(60 << 20));
        for _ in 0..3 {
            let stream_id = session.create_stream(large()).unwrap();
            session.start_stream(stream_id).unwrap();
            let delivery = session
                .claim_delivery(stream_id, Instant::now())
                .unwrap()
                .prepare(Priority::BACKGROUND, NonZeroUsize::MIN)
                .unwrap();
            session.complete_delivery(delivery).unwrap();
        }
        let session_id = session.id();
        repository.add_session(session);
        let store = Arc::new(SlowDeleteFrameStore {
            permits: tokio::sync::Semaphore::new(0),
            deleted: std::sync::atomic::AtomicUsize::new(0),
        });
        let handler = handler_over(repository, store.clone());
        let command = CreateStreamCommand {
            session_id: session_id.into(),
            source_data: large(),
            config: None,
        };

        let caller = tokio::time::timeout(
            Duration::from_millis(100),
            CommandHandlerGat::handle(&handler, command),
        )
        .await;
        assert!(caller.is_err(), "the caller gave up");
        store.permits.add_permits(1);

        store.wait_for_deletions(1).await;
    }

    impl SlowDeleteFrameStore {
        async fn wait_for_deletions(&self, count: usize) {
            tokio::time::timeout(Duration::from_secs(5), async {
                while self.deleted.load(std::sync::atomic::Ordering::SeqCst) < count {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the deletion finishes on its own");
        }
    }

    /// A repository holding `count` closed sessions of one stream each.
    fn closed_sessions(count: usize) -> Arc<MockRepository> {
        let repository = Arc::new(MockRepository::new());
        for _ in 0..count {
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            session.create_stream(JsonData::Null).unwrap();
            session.close().unwrap();
            repository.add_session(session);
        }
        repository
    }

    #[tokio::test]
    async fn test_eviction_goes_on_when_frames_cannot_be_deleted() {
        let store = Arc::new(UndeletableFrameStore::default());
        let handler = handler_over(closed_sessions(2), store.clone());

        let evicted = handler.evict_ended_sessions(Duration::ZERO).await.unwrap();

        assert_eq!(evicted, 2);
        assert_eq!(store.0.lock().len(), 2);
    }

    #[tokio::test]
    async fn test_eviction_deletes_the_frames_after_its_caller_is_dropped() {
        let store = Arc::new(SlowDeleteFrameStore {
            permits: tokio::sync::Semaphore::new(0),
            deleted: std::sync::atomic::AtomicUsize::new(0),
        });
        let handler = handler_over(closed_sessions(2), store.clone());

        let caller = tokio::time::timeout(
            Duration::from_millis(20),
            handler.evict_ended_sessions(Duration::ZERO),
        )
        .await;
        assert!(caller.is_err(), "the caller gave up");
        store.permits.add_permits(2);

        store.wait_for_deletions(2).await;
    }

    /// Give up on `command` once its mutation is committed and it waits for the
    /// frame store, then let the store answer and return what was published.
    async fn published_after_caller_gave_up<C: Send + Sync + 'static>(
        session: StreamSession,
        deletions: usize,
        command: C,
    ) -> Vec<DomainEvent>
    where
        SessionCommandHandler<MockRepository, TrackingEventPublisher, SlowDeleteFrameStore>:
            CommandHandlerGat<C, Response = ()>,
    {
        let repository = Arc::new(MockRepository::new());
        repository.add_session(session);
        let publisher = Arc::new(TrackingEventPublisher::new());
        let store = Arc::new(SlowDeleteFrameStore {
            permits: tokio::sync::Semaphore::new(0),
            deleted: std::sync::atomic::AtomicUsize::new(0),
        });
        let handler = SessionCommandHandler::new(
            repository,
            publisher.clone(),
            Arc::new(NoopDictionaryStore),
            store.clone(),
        );

        let caller = tokio::time::timeout(
            Duration::from_millis(20),
            CommandHandlerGat::handle(&handler, command),
        )
        .await;
        assert!(caller.is_err(), "the caller gave up");
        assert!(publisher.published_events().is_empty());
        store.permits.add_permits(deletions);

        store.wait_for_deletions(deletions).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while publisher.published_events().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the events are published");
        publisher.published_events()
    }

    #[tokio::test]
    async fn test_close_finishes_after_its_caller_is_dropped() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        session.create_stream(JsonData::Null).unwrap();
        session.create_stream(JsonData::Null).unwrap();
        session.take_events();
        let session_id = session.id().into();

        let published =
            published_after_caller_gave_up(session, 2, CloseSessionCommand { session_id }).await;

        assert!(
            published
                .iter()
                .any(|event| matches!(event, DomainEvent::SessionClosed { .. })),
            "{published:?}"
        );
    }

    #[tokio::test]
    async fn test_cancel_finishes_after_its_caller_is_dropped() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        for _ in 0..crate::domain::config::MAX_FINISHED_STREAMS_PER_SESSION {
            let id = session.create_stream(JsonData::Null).unwrap();
            session.cancel_stream(id).unwrap();
        }
        // Cancelling one more retires a finished stream, whose frames are purged.
        let last = session.create_stream(JsonData::Null).unwrap();
        session.take_events();
        let command = CancelStreamCommand {
            session_id: session.id().into(),
            stream_id: last.into(),
        };

        let published = published_after_caller_gave_up(session, 1, command).await;

        assert!(
            published
                .iter()
                .any(|event| matches!(event, DomainEvent::StreamCancelled { .. })),
            "{published:?}"
        );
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
            owner: Default::default(),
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
            owner: Default::default(),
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
            owner: Default::default(),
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
            owner: Default::default(),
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
                owner: Default::default(),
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
                owner: Default::default(),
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
    async fn test_starting_an_unknown_stream_is_not_found() {
        let repository = Arc::new(MockRepository::new());
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        repository.add_session(session);
        let handler = handler_over(repository, Arc::new(InMemoryFrameStore::new()));

        let result = handler
            .handle(StartStreamCommand {
                session_id: session_id.into(),
                stream_id: StreamId::new().into(),
            })
            .await;

        assert_matches!(result, Err(ApplicationError::NotFound(_)));
    }

    /// Without a permit only a document measured inline can be created.
    #[tokio::test(start_paused = true)]
    async fn test_only_a_large_document_waits_for_a_document_permit() {
        for (items, inline) in [(10, true), (2_000, false)] {
            let repository = Arc::new(MockRepository::new());
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            let session_id = session.id();
            repository.add_session(session);
            let mut handler = handler_over(repository, Arc::new(InMemoryFrameStore::new()));
            handler.document_permits = Arc::new(tokio::sync::Semaphore::new(0));

            let created = tokio::time::timeout(
                Duration::from_secs(1),
                handler.handle(CreateStreamCommand {
                    session_id: session_id.into(),
                    source_data: JsonData::array(vec![JsonData::integer(1); items]),
                    config: None,
                }),
            )
            .await;

            assert_eq!(created.is_ok(), inline, "{items} items");
        }
    }

    /// A patch frame whose encoding is as long as `text` and a little more.
    #[cfg(any(
        feature = "http-server",
        all(feature = "compression", not(target_arch = "wasm32"))
    ))]
    fn text_frame(text: usize) -> Frame {
        let patch = crate::domain::entities::frame::FramePatch::set(
            pjson_rs_domain::value_objects::JsonPath::new("$.text").unwrap(),
            JsonData::String("x".repeat(text)),
        );
        Frame::patch(StreamId::new(), 1, Priority::HIGH, vec![patch]).unwrap()
    }

    /// Without a permit only a response encoded inline can be produced.
    #[cfg(feature = "http-server")]
    #[tokio::test(start_paused = true)]
    async fn test_only_a_large_response_waits_for_a_document_permit() {
        for (text, inline) in [(10, true), (64 * 1024, false)] {
            let mut handler = handler_over(
                Arc::new(MockRepository::new()),
                Arc::new(InMemoryFrameStore::new()),
            );
            handler.document_permits = Arc::new(tokio::sync::Semaphore::new(0));

            let encoded = tokio::time::timeout(
                Duration::from_secs(1),
                handler.encode_frames(vec![text_frame(text)], |frames| frames.len()),
            )
            .await;

            assert_eq!(encoded.ok(), inline.then_some(1), "{text} bytes of text");
        }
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
                owner: Default::default(),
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

        /// Holds every training step until `release` hands out a permit.
        struct GatedStore {
            release: Semaphore,
            started: AtomicUsize,
            finished: AtomicUsize,
            evicted: AtomicUsize,
            /// The session of every training step, in the order they started.
            trained: parking_lot::Mutex<Vec<SessionId>>,
        }

        impl GatedStore {
            fn steps_of(&self, session_id: SessionId) -> usize {
                let trained = self.trained.lock();
                trained.iter().filter(|&&id| id == session_id).count()
            }
        }

        impl DictionaryStore for GatedStore {
            fn get_dictionary<'a>(
                &'a self,
                _: SessionId,
            ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
                Box::pin(async { Ok(None) })
            }

            fn train_if_ready<'a>(
                &'a self,
                session_id: SessionId,
                _: Vec<u8>,
            ) -> DictionaryFuture<'a, ()> {
                Box::pin(async move {
                    self.trained.lock().push(session_id);
                    self.started.fetch_add(1, Ordering::SeqCst);
                    self.release.acquire().await.unwrap().forget();
                    self.finished.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            }

            fn wants_samples(&self, _: SessionId) -> bool {
                true
            }

            fn evict_session<'a>(&'a self, _: SessionId) -> DictionaryFuture<'a, ()> {
                self.evicted.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Ok(()) })
            }
        }

        type GatedHandler =
            SessionCommandHandler<MockRepository, NoopEventPublisher, InMemoryFrameStore>;

        fn gated_handler() -> (GatedHandler, Arc<GatedStore>) {
            let store = Arc::new(GatedStore {
                release: Semaphore::new(0),
                started: AtomicUsize::new(0),
                finished: AtomicUsize::new(0),
                evicted: AtomicUsize::new(0),
                trained: parking_lot::Mutex::new(Vec::new()),
            });
            let handler = SessionCommandHandler::new(
                Arc::new(MockRepository::new()),
                Arc::new(NoopEventPublisher),
                store.clone(),
                Arc::new(InMemoryFrameStore::new()),
            );
            (handler, store)
        }

        /// Generates the frames of a new stream of a new session; the training
        /// stays gated.
        async fn generate(handler: &GatedHandler) -> (SessionId, usize) {
            let session_id = new_session(handler).await;
            (session_id, generate_in(handler, session_id).await)
        }

        async fn new_session(handler: &GatedHandler) -> SessionId {
            handler
                .handle(CreateSessionCommand {
                    owner: Default::default(),
                    config: SessionConfig::default(),
                    client: ClientInfo::default(),
                })
                .await
                .unwrap()
        }

        /// Generates the frames of a new stream of `session_id` and counts them.
        async fn generate_in(handler: &GatedHandler, session_id: SessionId) -> usize {
            let stream_id = handler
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
                    stream_id: stream_id.into(),
                })
                .await
                .unwrap();
            let generated = handler.handle(GenerateFramesCommand {
                session_id: session_id.into(),
                stream_id: stream_id.into(),
                priority_threshold: crate::application::dto::PriorityDto::new(1).unwrap(),
                max_frames: std::num::NonZeroUsize::new(8).unwrap(),
            });
            let frames = tokio::time::timeout(Duration::from_secs(5), generated)
                .await
                .expect("the response does not wait for training")
                .unwrap();
            frames.len()
        }

        async fn eventually(condition: impl Fn() -> bool) {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !condition() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("condition is reached");
        }

        /// Regression test for #1040.
        #[tokio::test]
        async fn test_generate_frames_does_not_wait_for_training() {
            let (handler, store) = gated_handler();
            let idle = handler.training_permits.available_permits();

            let (_, frames) = generate(&handler).await;

            assert_eq!(store.finished.load(Ordering::SeqCst), 0);
            store.release.add_permits(frames);
            // The permit is returned after the task has decided on eviction.
            eventually(|| handler.training_permits.available_permits() == idle).await;
            assert_eq!(store.finished.load(Ordering::SeqCst), frames);
            assert_eq!(store.evicted.load(Ordering::SeqCst), 0);
        }

        /// Regression test for #1062.
        #[tokio::test]
        async fn test_one_session_holds_one_training_permit() {
            let (mut handler, store) = gated_handler();
            handler.training_permits = Arc::new(Semaphore::new(2));
            let busy = new_session(&handler).await;
            let other = new_session(&handler).await;

            let busy_frames = generate_in(&handler, busy).await;
            generate_in(&handler, busy).await;
            let other_frames = generate_in(&handler, other).await;
            eventually(|| store.started.load(Ordering::SeqCst) == 2).await;

            assert_eq!((store.steps_of(busy), store.steps_of(other)), (1, 1));

            // The session trains again once its task is done.
            store.release.add_permits(busy_frames + other_frames);
            eventually(|| handler.training_permits.available_permits() == 2).await;
            generate_in(&handler, busy).await;
            eventually(|| store.steps_of(busy) == busy_frames + 1).await;
        }

        /// Regression test for #1060.
        #[tokio::test]
        async fn test_training_and_close_copy_no_session() {
            let (handler, store) = gated_handler();
            let idle = handler.training_permits.available_permits();
            let (session_id, frames) = generate(&handler).await;
            store.release.add_permits(frames);
            eventually(|| handler.training_permits.available_permits() == idle).await;

            handler
                .handle(CloseSessionCommand {
                    session_id: session_id.into(),
                })
                .await
                .unwrap();

            assert_eq!(handler.repository.full_reads(), 0);
        }

        #[derive(Debug, Clone, Copy)]
        enum Ended {
            Closed,
            Removed,
        }

        #[tokio::test]
        async fn test_training_that_outlives_its_session_evicts_the_dictionary_again() {
            for ended in [Ended::Closed, Ended::Removed] {
                let (handler, store) = gated_handler();
                let (session_id, frames) = generate(&handler).await;
                eventually(|| store.started.load(Ordering::SeqCst) == 1).await;

                handler
                    .handle(CloseSessionCommand {
                        session_id: session_id.into(),
                    })
                    .await
                    .unwrap();
                assert_eq!(store.evicted.load(Ordering::SeqCst), 1);
                if matches!(ended, Ended::Removed) {
                    let repository = &handler.repository;
                    repository
                        .evict_ended_sessions(Duration::ZERO)
                        .await
                        .unwrap();
                    assert!(repository.find_session(session_id).await.unwrap().is_none());
                }
                store.release.add_permits(frames);

                eventually(|| store.evicted.load(Ordering::SeqCst) == 2).await;
            }
        }

        #[tokio::test]
        async fn test_training_is_skipped_without_a_free_permit() {
            let (mut handler, store) = gated_handler();
            handler.training_permits = Arc::new(Semaphore::new(0));

            generate(&handler).await;
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }

            assert_eq!(store.started.load(Ordering::SeqCst), 0);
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

        /// Without a permit only a sample encoded inline reaches the store.
        #[tokio::test(start_paused = true)]
        async fn test_only_a_large_sample_waits_for_a_document_permit() {
            for (text, inline) in [(10, true), (64 * 1024, false)] {
                let store = Arc::new(CountingDictionaryStore::new());
                let mut handler = SessionCommandHandler::new(
                    Arc::new(MockRepository::new()),
                    Arc::new(NoopEventPublisher),
                    store.clone(),
                    Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new()),
                );
                handler.document_permits = Arc::new(tokio::sync::Semaphore::new(0));

                let trained = tokio::time::timeout(
                    Duration::from_secs(1),
                    handler.train_from_frames(SessionId::new(), &[text_frame(text)]),
                )
                .await;

                assert_eq!(trained.is_ok(), inline, "{text} bytes of text");
                assert_eq!(store.call_count(), usize::from(inline));
            }
        }

        #[tokio::test]
        async fn test_training_yields_the_worker_between_samples() {
            let store = Arc::new(CountingDictionaryStore::new());
            let handler = SessionCommandHandler::new(
                Arc::new(MockRepository::new()),
                Arc::new(NoopEventPublisher),
                store.clone(),
                Arc::new(crate::infrastructure::adapters::InMemoryFrameStore::new()),
            );
            let frames = [text_frame(1), text_frame(2), text_frame(3)];

            let mut training = std::pin::pin!(handler.train_from_frames(SessionId::new(), &frames));

            assert!(futures::poll!(training.as_mut()).is_pending());
            assert_eq!(store.call_count(), 1);
            training.await;
            assert_eq!(store.call_count(), 3);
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
                owner: Default::default(),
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
    async fn test_generate_frames_commits_nothing_when_the_frame_store_fails() {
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
                owner: Default::default(),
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

        assert_eq!(
            event_publisher.published_events().len(),
            events_before,
            "nothing is committed, so nothing is published"
        );
        let session = repository.find_session(session_id).await.unwrap().unwrap();
        assert!(
            session
                .streams()
                .iter()
                .all(|(_, stream)| stream.is_active())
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
                owner: Default::default(),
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
