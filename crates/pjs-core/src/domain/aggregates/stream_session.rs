//! StreamSession aggregate root managing multiple streams

use super::delivery::{ClaimRecord, StreamVersion};
use crate::domain::{
    DomainError, DomainResult,
    aggregates::{
        ClientInfo, CompleteRejected, DeliveryClaim, DeliveryEpoch, StreamDelivery,
        delivery::DELIVERY_LEASE,
    },
    config::limits::{
        MAX_CONCURRENT_STREAMS_PER_SESSION, MAX_FINISHED_STREAMS_PER_SESSION,
        MAX_SESSION_RETAINED_BYTES, MAX_SESSION_TIMEOUT_SECONDS,
    },
    entities::{
        Frame, FramePlan, SourceDocument, Stream, StreamMap,
        stream::{StreamConfig, StreamState},
    },
    events::{DomainEvent, SessionState},
    ports::{SystemTimeProvider, TimeProvider},
    principal::Principal,
    value_objects::{JsonData, Priority, SessionId, StreamId},
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default [`TimeProvider`] used when a session is constructed without an
/// explicit one, and when a deserialized session needs one filled back in
/// (trait objects are not `Deserialize`, so the field is skipped on the wire).
fn default_time_provider() -> Arc<dyn TimeProvider> {
    Arc::new(SystemTimeProvider)
}

/// Session lifetime in whole seconds, guaranteed to be in
/// `1..=`[`MAX_SESSION_TIMEOUT_SECONDS`].
///
/// The bound makes every conversion to a signed duration total, so building
/// or extending a session can neither panic nor move its expiry backward.
/// It is carried on the wire as a plain `u64` and validated on decode.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::aggregates::SessionTimeout;
///
/// let timeout = SessionTimeout::try_from(1800u64).unwrap();
/// assert_eq!(timeout.as_duration().as_secs(), 1800);
/// assert!(SessionTimeout::try_from(0u64).is_err());
/// assert!(SessionTimeout::try_from(u64::MAX).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct SessionTimeout(NonZeroU32);

impl SessionTimeout {
    /// The timeout as a standard [`Duration`].
    #[must_use]
    pub fn as_duration(self) -> Duration {
        Duration::from_secs(u64::from(self.0.get()))
    }

    fn as_signed_duration(self) -> jiff::SignedDuration {
        jiff::SignedDuration::from_secs(i64::from(self.0.get()))
    }
}

impl Default for SessionTimeout {
    /// One hour.
    fn default() -> Self {
        Self(const { NonZeroU32::new(3600).unwrap() })
    }
}

impl TryFrom<u64> for SessionTimeout {
    type Error = DomainError;

    fn try_from(seconds: u64) -> Result<Self, Self::Error> {
        u32::try_from(seconds)
            .ok()
            .filter(|_| seconds <= MAX_SESSION_TIMEOUT_SECONDS)
            .and_then(NonZeroU32::new)
            .map(Self)
            .ok_or_else(|| {
                DomainError::InvalidInput(format!(
                    "session timeout must be 1..={MAX_SESSION_TIMEOUT_SECONDS} seconds, got {seconds}"
                ))
            })
    }
}

impl From<SessionTimeout> for u64 {
    fn from(timeout: SessionTimeout) -> Self {
        u64::from(timeout.0.get())
    }
}

/// Per-session stream cap, guaranteed to be in
/// `1..=`[`MAX_CONCURRENT_STREAMS_PER_SESSION`].
///
/// A zero cap would make a session unusable and an unbounded one lets a
/// single request reserve unbounded memory, so both are unrepresentable. It
/// is carried on the wire as a plain number and validated on decode.
///
/// # Examples
///
/// ```
/// use pjson_rs::domain::aggregates::stream_session::MaxConcurrentStreams;
///
/// let cap = MaxConcurrentStreams::try_from(25usize).unwrap();
/// assert_eq!(cap.get(), 25);
/// assert!(MaxConcurrentStreams::try_from(0usize).is_err());
/// assert!(MaxConcurrentStreams::try_from(1_001usize).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "usize", into = "usize")]
pub struct MaxConcurrentStreams(NonZeroUsize);

impl MaxConcurrentStreams {
    /// The cap as a plain count.
    #[must_use]
    pub fn get(self) -> usize {
        self.0.get()
    }
}

impl Default for MaxConcurrentStreams {
    /// Ten streams.
    fn default() -> Self {
        Self(const { NonZeroUsize::new(10).unwrap() })
    }
}

impl TryFrom<usize> for MaxConcurrentStreams {
    type Error = DomainError;

    fn try_from(count: usize) -> Result<Self, Self::Error> {
        NonZeroUsize::new(count)
            .filter(|n| n.get() <= MAX_CONCURRENT_STREAMS_PER_SESSION)
            .map(Self)
            .ok_or_else(|| {
                DomainError::InvalidInput(format!(
                    "max_concurrent_streams must be 1..={MAX_CONCURRENT_STREAMS_PER_SESSION}, got {count}"
                ))
            })
    }
}

impl From<MaxConcurrentStreams> for usize {
    fn from(cap: MaxConcurrentStreams) -> Self {
        cap.get()
    }
}

/// Session configuration
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionConfig {
    /// Maximum concurrent streams
    pub max_concurrent_streams: MaxConcurrentStreams,
    /// Session lifetime; encoded as `session_timeout_seconds`
    #[serde(rename = "session_timeout_seconds")]
    pub session_timeout: SessionTimeout,
    /// Default stream configuration
    pub default_stream_config: StreamConfig,
    /// Custom metadata
    pub metadata: HashMap<String, String>,
}

/// Session statistics and monitoring
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionStats {
    /// Total number of streams the session has hosted.
    pub total_streams: u64,
    /// Number of streams currently in an active state.
    pub active_streams: u64,
    /// Number of streams that completed successfully.
    pub completed_streams: u64,
    /// Number of streams that terminated with an error.
    pub failed_streams: u64,
    /// Total number of frames emitted by the session.
    pub total_frames: u64,
    /// Total estimated payload bytes emitted by the session, accumulated
    /// from [`Frame::estimated_size`] over every frame batch produced by
    /// [`StreamSession::commit_stream_frames`] and
    /// [`StreamSession::complete_delivery`].
    pub total_bytes: u64,
    /// Lifetime arithmetic mean of per-stream duration, in milliseconds,
    /// over streams that completed successfully (never updated by
    /// [`StreamSession::fail_stream`]). Each sample is a stream's
    /// `completed_at - created_at`, so it includes time spent queued/preparing
    /// before [`StreamSession::start_stream`], not just time spent actively
    /// streaming. Computed via Welford's running-mean formula, so a single
    /// slow or fast outlier from long ago carries the same weight as one from
    /// a moment ago — it never decays. For a recency-sensitive signal (e.g.
    /// health monitoring), use [`Self::recent_avg_duration_ms`] instead.
    pub average_stream_duration_ms: f64,
    /// Recency-weighted mean of per-stream duration, in milliseconds, over
    /// streams that completed successfully. Computed as a fixed-alpha
    /// (0.5) exponential moving average — `recent = 0.5 * duration + 0.5 *
    /// recent` — seeded with the first observed duration, so recent samples
    /// dominate and old ones decay away. Use
    /// [`Self::average_stream_duration_ms`] for the true lifetime average
    /// instead.
    pub recent_avg_duration_ms: f64,
}

/// Wire form of [`StreamSession`]; decoding goes through it so the
/// stream/session id cross-check runs on every decode.
#[derive(Deserialize)]
struct StreamSessionWire {
    #[serde(with = "pjson_rs_domain::serde_support::session_id")]
    id: SessionId,
    #[serde(default)]
    owner: Principal,
    state: SessionState,
    config: SessionConfig,
    stats: SessionStats,
    created_at: Timestamp,
    updated_at: Timestamp,
    expires_at: Timestamp,
    completed_at: Option<Timestamp>,
    streams: StreamMap,
    finished_streams: Vec<uuid::Uuid>,
    pending_events: VecDeque<DomainEvent>,
    #[serde(flatten)]
    client: ClientInfo,
    #[serde(default)]
    next_delivery_epoch: u64,
    #[serde(default)]
    delivery_claims: Vec<ClaimWire>,
}

/// Persisted form of one delivery claim. The lease is monotonic in process, so
/// it travels as a wall-clock deadline.
#[derive(Serialize, Deserialize)]
struct ClaimWire {
    stream_id: uuid::Uuid,
    epoch: u64,
    expires_at: Timestamp,
}

fn decode_claims(
    claims: Vec<ClaimWire>,
    next_epoch: u64,
    streams: &StreamMap,
    now: Timestamp,
) -> DomainResult<HashMap<StreamId, ClaimRecord>> {
    let ids: HashMap<uuid::Uuid, StreamId> =
        streams.iter().map(|(id, _)| (id.as_uuid(), id)).collect();
    let mut decoded = HashMap::new();
    for claim in claims {
        let record = ids.get(&claim.stream_id).and_then(|&stream_id| {
            let remaining = Duration::try_from(claim.expires_at.duration_since(now))
                .unwrap_or(Duration::ZERO)
                .min(DELIVERY_LEASE);
            let record = ClaimRecord {
                epoch: DeliveryEpoch(claim.epoch),
                expires_at: Instant::now() + remaining,
            };
            (1..=next_epoch)
                .contains(&claim.epoch)
                .then_some((stream_id, record))
        });
        let unique = record.is_some_and(|(id, record)| decoded.insert(id, record).is_none());
        if !unique {
            return Err(DomainError::InvalidInput(format!(
                "invalid delivery claim for stream {}",
                claim.stream_id
            )));
        }
    }
    Ok(decoded)
}

impl TryFrom<StreamSessionWire> for StreamSession {
    type Error = DomainError;

    fn try_from(wire: StreamSessionWire) -> Result<Self, Self::Error> {
        if let Some(foreign) = wire.streams.values().find(|s| s.session_id() != wire.id) {
            return Err(DomainError::InvalidInput(format!(
                "stream {} belongs to session {}, not {}",
                foreign.id(),
                foreign.session_id(),
                wire.id
            )));
        }
        let finished_streams = decode_finish_order(&wire.finished_streams, &wire.streams)?;
        let active = wire.streams.iter().filter(|(_, s)| s.is_active()).count();
        if wire.stats.active_streams != active as u64 {
            return Err(DomainError::InvalidInput(format!(
                "stats.active_streams is {} but {active} streams are active",
                wire.stats.active_streams
            )));
        }
        let time_provider = default_time_provider();
        let delivery_claims = decode_claims(
            wire.delivery_claims,
            wire.next_delivery_epoch,
            &wire.streams,
            time_provider.now(),
        )?;
        Ok(Self {
            id: wire.id,
            owner: wire.owner,
            state: wire.state,
            config: wire.config,
            stats: wire.stats,
            created_at: wire.created_at,
            updated_at: wire.updated_at,
            expires_at: wire.expires_at,
            completed_at: wire.completed_at,
            streams: wire.streams,
            finished_streams,
            pending_events: wire.pending_events,
            client: wire.client,
            time_provider,
            delivery_claims,
            next_delivery_epoch: wire.next_delivery_epoch,
        })
    }
}

/// The finish order must name every finished stream exactly once, or the
/// retention bound would not hold.
fn decode_finish_order(
    order: &[uuid::Uuid],
    streams: &StreamMap,
) -> DomainResult<VecDeque<StreamId>> {
    let mut unlisted: HashMap<uuid::Uuid, StreamId> = streams
        .iter()
        .filter(|(_, stream)| stream.is_finished())
        .map(|(id, _)| (id.as_uuid(), id))
        .collect();
    let decoded: Option<VecDeque<StreamId>> =
        order.iter().map(|uuid| unlisted.remove(uuid)).collect();
    decoded
        .filter(|_| unlisted.is_empty() && order.len() <= MAX_FINISHED_STREAMS_PER_SESSION)
        .ok_or_else(|| {
            DomainError::InvalidInput(
                "finished_streams must list each finished stream once".to_string(),
            )
        })
}

/// Borrowed encoding view of [`StreamSession`], carrying the effective state.
#[derive(Serialize)]
struct StreamSessionRef<'a> {
    #[serde(with = "pjson_rs_domain::serde_support::session_id")]
    id: SessionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a Principal>,
    state: &'a SessionState,
    config: &'a SessionConfig,
    stats: &'a SessionStats,
    created_at: Timestamp,
    updated_at: Timestamp,
    expires_at: Timestamp,
    completed_at: Option<Timestamp>,
    streams: &'a StreamMap,
    finished_streams: Vec<uuid::Uuid>,
    pending_events: &'a VecDeque<DomainEvent>,
    #[serde(flatten)]
    client: &'a ClientInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_delivery_epoch: Option<NonZeroU64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    delivery_claims: Vec<ClaimWire>,
}

impl Serialize for StreamSession {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.encoding_view(Some(&self.owner)).serialize(serializer)
    }
}

/// Encode a session for clients: the owner, which names a credential, and the
/// delivery claims are left out.
pub(crate) fn serialize_without_owner<S: serde::Serializer>(
    session: &StreamSession,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    session.encoding_view(None).serialize(serializer)
}

/// [`serialize_without_owner`] for a list of sessions.
pub(crate) fn serialize_all_without_owner<S: serde::Serializer>(
    sessions: &[StreamSession],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(sessions.iter().map(|session| session.encoding_view(None)))
}

impl StreamSession {
    fn encoding_view<'a>(&'a self, owner: Option<&'a Principal>) -> StreamSessionRef<'a> {
        StreamSessionRef {
            id: self.id,
            owner,
            state: self.state(),
            config: &self.config,
            stats: &self.stats,
            created_at: self.created_at,
            updated_at: self.updated_at,
            expires_at: self.expires_at,
            completed_at: self.completed_at,
            streams: &self.streams,
            finished_streams: self
                .finished_streams
                .iter()
                .map(|id| id.as_uuid())
                .collect(),
            pending_events: &self.pending_events,
            client: &self.client,
            next_delivery_epoch: owner.and(NonZeroU64::new(self.next_delivery_epoch)),
            delivery_claims: owner.map_or_else(Vec::new, |_| self.encode_claims()),
        }
    }

    /// Claims of evicted streams are dropped: they can no longer be committed.
    fn encode_claims(&self) -> Vec<ClaimWire> {
        let (now, wall) = (Instant::now(), self.time_provider.now());
        let mut claims: Vec<ClaimWire> = self
            .delivery_claims
            .iter()
            .filter(|(id, _)| self.streams.get(**id).is_some())
            .map(|(id, claim)| ClaimWire {
                stream_id: id.as_uuid(),
                epoch: claim.epoch.0,
                expires_at: wall
                    .checked_add(claim.expires_at.saturating_duration_since(now))
                    .unwrap_or(Timestamp::MAX),
            })
            .collect();
        claims.sort_by_key(|claim| claim.epoch);
        claims
    }
}

/// StreamSession aggregate root - manages multiple prioritized streams
///
/// Decoding rejects a session whose streams do not all carry its own id.
///
/// A session that is initializing or active past its expiry reports, and
/// serializes, [`SessionState::Expired`].
#[derive(Clone, Deserialize)]
#[serde(try_from = "StreamSessionWire")]
pub struct StreamSession {
    id: SessionId,
    /// Who created the session; never changes afterwards.
    owner: Principal,
    state: SessionState,
    config: SessionConfig,
    stats: SessionStats,
    created_at: Timestamp,
    updated_at: Timestamp,
    expires_at: Timestamp,
    completed_at: Option<Timestamp>,

    // Aggregate state
    streams: StreamMap,
    /// Retained finished streams, longest-finished first.
    finished_streams: VecDeque<StreamId>,
    pending_events: VecDeque<DomainEvent>,

    // Session metadata
    client: ClientInfo,

    /// Source of "now" for expiry, timeout, and event timestamps.
    ///
    /// Not part of the wire format: a `dyn TimeProvider` cannot be
    /// (de)serialized, so it is skipped and restored to [`SystemTimeProvider`]
    /// on deserialize — matching the pre-existing behavior where a
    /// deserialized session always used real system time.
    time_provider: Arc<dyn TimeProvider>,

    /// In-flight deliveries; persisted so that a reload keeps them exclusive.
    delivery_claims: HashMap<StreamId, ClaimRecord>,
    next_delivery_epoch: u64,
}

impl std::fmt::Debug for StreamSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSession")
            .field("id", &self.id)
            .field("owner", &self.owner)
            .field("state", &self.state)
            .field("config", &self.config)
            .field("stats", &self.stats)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("expires_at", &self.expires_at)
            .field("completed_at", &self.completed_at)
            .field("streams", &self.streams)
            .field("pending_events", &self.pending_events)
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl StreamSession {
    /// Create new session, using real system time for expiry and event timestamps.
    pub fn new(config: SessionConfig) -> Self {
        Self::with_time_provider(config, default_time_provider())
    }

    /// Create new session with an explicit [`TimeProvider`].
    ///
    /// Lets callers inject a fake clock so that expiry, timeout, and
    /// timestamp-ordering logic (`created_at`, `updated_at`, `expires_at`,
    /// and event timestamps) can be tested deterministically instead of
    /// relying on real wall-clock delays. Streams created through
    /// [`Self::create_stream`] share the same clock, so the session and its
    /// streams always agree on the time.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::stream_session::{SessionConfig, StreamSession};
    /// use pjson_rs::domain::ports::SystemTimeProvider;
    /// use std::sync::Arc;
    ///
    /// let session = StreamSession::with_time_provider(
    ///     SessionConfig::default(),
    ///     Arc::new(SystemTimeProvider),
    /// );
    /// assert!(!session.is_expired());
    /// ```
    pub fn with_time_provider(config: SessionConfig, time_provider: Arc<dyn TimeProvider>) -> Self {
        let now = time_provider.now();
        let expires_at = now
            .checked_add(config.session_timeout.as_signed_duration())
            .unwrap_or(Timestamp::MAX);

        Self {
            id: SessionId::new(),
            owner: Principal::Anonymous,
            state: SessionState::Initializing,
            config,
            stats: SessionStats::default(),
            created_at: now,
            updated_at: now,
            expires_at,
            completed_at: None,
            streams: StreamMap::new(),
            pending_events: VecDeque::new(),
            finished_streams: VecDeque::new(),
            client: ClientInfo::default(),
            time_provider,
            delivery_claims: HashMap::new(),
            next_delivery_epoch: 0,
        }
    }

    /// Hand a new session to `owner`; [`Self::new`] creates anonymous sessions.
    #[must_use]
    pub fn with_owner(mut self, owner: Principal) -> Self {
        self.owner = owner;
        self
    }

    /// Who may access the session.
    pub fn owner(&self) -> &Principal {
        &self.owner
    }

    /// Get session ID
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// Get current state
    pub fn state(&self) -> &SessionState {
        match self.state {
            SessionState::Initializing | SessionState::Active if self.is_expired() => {
                &SessionState::Expired
            }
            _ => &self.state,
        }
    }

    /// Get configuration
    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    /// Get statistics
    pub fn stats(&self) -> &SessionStats {
        &self.stats
    }

    /// Get creation timestamp
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }

    /// Get last update timestamp
    pub fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    /// Get expiration timestamp
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }

    /// Get completion timestamp
    pub fn completed_at(&self) -> Option<Timestamp> {
        self.completed_at
    }

    /// Metadata about the owning client; empty until [`Self::set_client`].
    #[must_use]
    pub fn client(&self) -> &ClientInfo {
        &self.client
    }

    /// Get session duration if completed
    pub fn duration(&self) -> Option<jiff::SignedDuration> {
        self.completed_at
            .map(|end| end.duration_since(self.created_at))
    }

    /// Check if session is expired
    pub fn is_expired(&self) -> bool {
        self.time_provider.now() > self.expires_at
    }

    /// Whether the session may be dropped from storage: it ended at least
    /// `grace` ago and no delivery holds a claim at `now`.
    ///
    /// A session ends when it is closed or, failing that, when it expires. The
    /// end is measured on the session's own [`TimeProvider`], claims on `now`.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use std::time::{Duration, Instant};
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// session.activate().unwrap();
    /// assert!(!session.is_evictable(Duration::ZERO, Instant::now()));
    ///
    /// session.close().unwrap();
    /// assert!(session.is_evictable(Duration::ZERO, Instant::now()));
    /// assert!(!session.is_evictable(Duration::from_secs(60), Instant::now()));
    /// ```
    #[must_use]
    pub fn is_evictable(&self, grace: Duration, now: Instant) -> bool {
        let ended_at = self
            .completed_at
            .or_else(|| self.is_expired().then_some(self.expires_at));
        let past_grace = ended_at
            .and_then(|ended| ended.checked_add(grace).ok())
            .is_some_and(|deadline| deadline <= self.time_provider.now());
        past_grace
            && self
                .delivery_claims
                .values()
                .all(|claim| claim.expires_at <= now)
    }

    /// Check if session is active
    pub fn is_active(&self) -> bool {
        matches!(self.state(), SessionState::Active)
    }

    /// Get all streams
    pub fn streams(&self) -> &StreamMap {
        &self.streams
    }

    /// Get stream by ID
    pub fn stream(&self, stream_id: StreamId) -> Option<&Stream> {
        self.streams.get(stream_id)
    }

    /// Update configuration of a child stream through the aggregate root.
    ///
    /// Child mutations must flow through the aggregate so the session-level
    /// timestamp is bumped and a [`DomainEvent::StreamConfigUpdated`] event is
    /// raised. Application code MUST NOT reach into `Stream` directly to
    /// mutate config — the previous `get_stream_mut` accessor that allowed
    /// this was a DDD violation (see issue #259).
    pub fn update_stream_config(
        &mut self,
        stream_id: StreamId,
        config: StreamConfig,
    ) -> DomainResult<()> {
        self.ensure_active()?;
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        stream.update_config(config)?;
        self.update_timestamp();

        self.add_event(DomainEvent::StreamConfigUpdated {
            session_id: self.id,
            stream_id,
            timestamp: self.time_provider.now(),
        });

        Ok(())
    }

    /// Plan the delivery of a child stream without mutating anything; the
    /// expensive half of frame generation, safe to run outside a lock.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidSessionState`] unless the session is
    /// active, [`DomainError::StreamNotFound`] for an unknown stream and
    /// [`DomainError::InvalidStreamState`] unless the stream is `Streaming`.
    pub fn plan_stream_frames(
        &self,
        stream_id: StreamId,
        priority_threshold: Priority,
    ) -> DomainResult<FramePlan> {
        self.plannable_stream(stream_id)?
            .plan_frames(priority_threshold)
    }

    /// The session checks of [`Self::plan_stream_frames`], for a repository
    /// that copies this one stream out of its lock and plans there.
    pub(crate) fn plannable_stream(&self, stream_id: StreamId) -> DomainResult<&Stream> {
        self.ensure_active()?;
        self.streams
            .get(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))
    }

    /// Commit a plan from [`Self::plan_stream_frames`]: emit the skeleton, at
    /// most `max_patch_frames` patch frames and the completion frame, and
    /// complete the stream.
    ///
    /// # Errors
    ///
    /// As [`Self::plan_stream_frames`], plus
    /// [`DomainError::InvariantViolation`] for a plan of another stream.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::value_objects::{JsonData, Priority};
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// session.activate().unwrap();
    /// let id = session.create_stream(JsonData::Bool(true)).unwrap();
    /// session.start_stream(id).unwrap();
    ///
    /// let plan = session.plan_stream_frames(id, Priority::BACKGROUND).unwrap();
    /// let frames = session
    ///     .commit_stream_frames(id, plan, std::num::NonZeroUsize::MIN)
    ///     .unwrap();
    ///
    /// assert_eq!(frames.len(), 3);
    /// assert_eq!(session.stats().active_streams, 0);
    /// ```
    pub fn commit_stream_frames(
        &mut self,
        stream_id: StreamId,
        plan: FramePlan,
        max_patch_frames: NonZeroUsize,
    ) -> DomainResult<Vec<Frame>> {
        self.ensure_active()?;
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        let bytes_before = stream.stats().total_bytes;
        let frames = stream.commit_frame_plan(plan, max_patch_frames)?;
        let bytes_after = stream.stats().total_bytes;
        let duration = stream.duration();

        self.record_delivered(
            stream_id,
            frames.len(),
            bytes_after - bytes_before,
            duration,
        );

        Ok(frames)
    }

    /// Claim the exclusive right to deliver `stream_id` until `now` plus
    /// [`DELIVERY_LEASE`]. An expired claim is replaced.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::plan_stream_frames`] for the session and stream, and
    /// [`DomainError::ConcurrencyConflict`] while another claim is unexpired.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::value_objects::{JsonData, Priority};
    /// use std::num::NonZeroUsize;
    /// use std::time::Instant;
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// session.activate()?;
    /// let id = session.create_stream(JsonData::Bool(true))?;
    /// session.start_stream(id)?;
    ///
    /// let claim = session.claim_delivery(id, Instant::now())?;
    /// assert!(session.claim_delivery(id, Instant::now()).is_err());
    ///
    /// let delivery = claim.prepare(Priority::BACKGROUND, NonZeroUsize::MIN)?;
    /// // Store `delivery.frames()` here, then commit.
    /// assert_eq!(session.complete_delivery(delivery)?.len(), 3);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn claim_delivery(
        &mut self,
        stream_id: StreamId,
        now: Instant,
    ) -> DomainResult<DeliveryClaim> {
        let stream = self.plannable_stream(stream_id)?;
        if !matches!(stream.state(), StreamState::Streaming) {
            return Err(DomainError::InvalidStreamState(format!(
                "Cannot deliver a stream in state {:?}",
                stream.state()
            )));
        }
        if self
            .delivery_claims
            .get(&stream_id)
            .is_some_and(|claim| claim.expires_at > now)
        {
            return Err(DomainError::ConcurrencyConflict(format!(
                "Stream {stream_id} is already being delivered"
            )));
        }
        let stream = stream.clone();
        // Claims of evicted streams would otherwise accumulate.
        let streams = &self.streams;
        self.delivery_claims
            .retain(|id, claim| streams.get(*id).is_some() || claim.expires_at > now);
        self.next_delivery_epoch = self.next_delivery_epoch.checked_add(1).ok_or_else(|| {
            DomainError::InvalidSessionState("delivery epochs are exhausted".to_string())
        })?;
        let epoch = DeliveryEpoch(self.next_delivery_epoch);
        self.delivery_claims.insert(
            stream_id,
            ClaimRecord {
                epoch,
                expires_at: now + DELIVERY_LEASE,
            },
        );
        Ok(DeliveryClaim {
            session_id: self.id,
            epoch,
            stream,
        })
    }

    /// Commit a delivery whose frames are stored: complete the stream, account
    /// the frames and release the claim.
    ///
    /// # Errors
    ///
    /// [`CompleteRejected`]; the session is then unchanged.
    pub fn complete_delivery(
        &mut self,
        delivery: StreamDelivery,
    ) -> Result<Vec<Frame>, CompleteRejected> {
        let stream_id = delivery.stream_id();
        if delivery.session_id != self.id {
            return Err(CompleteRejected::ClaimLost);
        }
        // Nobody can claim an evicted stream, so its stored frames are safe to delete.
        if self.streams.get(stream_id).is_none() {
            return Err(CompleteRejected::StreamNotDeliverable);
        }
        let holds_claim = self
            .delivery_claims
            .get(&stream_id)
            .is_some_and(|claim| claim.epoch == delivery.epoch);
        if !holds_claim {
            return Err(CompleteRejected::ClaimLost);
        }
        let unchanged = self.is_active()
            && self.streams.get(stream_id).is_some_and(|stream| {
                matches!(stream.state(), StreamState::Streaming)
                    && StreamVersion::of(stream) == delivery.base
            });
        if !unchanged {
            return Err(CompleteRejected::StreamNotDeliverable);
        }

        self.delivery_claims.remove(&stream_id);
        let duration = delivery.stream.duration();
        self.streams.insert(delivery.stream);
        self.record_delivered(stream_id, delivery.frames.len(), delivery.bytes, duration);
        Ok(delivery.frames)
    }

    /// Release the claim of `stream_id` if it still belongs to `epoch`.
    pub fn abandon_delivery(&mut self, stream_id: StreamId, epoch: DeliveryEpoch) {
        if self
            .delivery_claims
            .get(&stream_id)
            .is_some_and(|claim| claim.epoch == epoch)
        {
            self.delivery_claims.remove(&stream_id);
        }
    }

    /// Statistics and events of a stream whose frames were just committed.
    fn record_delivered(
        &mut self,
        stream_id: StreamId,
        frame_count: usize,
        bytes: u64,
        duration: Option<jiff::SignedDuration>,
    ) {
        self.stats.total_frames += frame_count as u64;
        self.stats.total_bytes += bytes;
        self.add_event(DomainEvent::FramesBatched {
            session_id: self.id,
            frame_count,
            timestamp: self.time_provider.now(),
        });
        self.record_completion(stream_id, duration);
    }

    /// Activate session
    pub fn activate(&mut self) -> DomainResult<()> {
        match self.state {
            SessionState::Initializing => {
                self.state = SessionState::Active;
                self.update_timestamp();

                self.add_event(DomainEvent::SessionActivated {
                    session_id: self.id,
                    timestamp: self.time_provider.now(),
                });

                Ok(())
            }
            _ => Err(DomainError::InvalidStateTransition(format!(
                "Cannot activate session from state: {:?}",
                self.state
            ))),
        }
    }

    /// Upper estimate of the memory the streams of this session retain, the
    /// sum of [`Stream::retained_bytes`](crate::domain::entities::Stream::retained_bytes).
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::value_objects::JsonData;
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// session.activate().unwrap();
    /// assert_eq!(session.retained_bytes(), 0);
    /// session.create_stream(JsonData::Null).unwrap();
    /// assert!(session.retained_bytes() > 0);
    /// ```
    pub fn retained_bytes(&self) -> usize {
        self.streams.values().fold(0, |total, stream| {
            total.saturating_add(stream.retained_bytes())
        })
    }

    /// Create new stream in this session.
    ///
    /// A session retains at most [`MAX_SESSION_RETAINED_BYTES`]: the oldest
    /// finished streams are evicted to make room for the new one.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidSessionState`] unless the session is
    /// active, [`DomainError::InvalidInput`] for a document that alone exceeds
    /// the session bound and [`DomainError::TooManyStreams`] when the active
    /// streams leave no room, by count or by size. A refusal changes nothing.
    pub fn create_stream(&mut self, source_data: JsonData) -> DomainResult<StreamId> {
        self.insert_stream(source_data.into())
    }

    fn insert_stream(&mut self, document: SourceDocument) -> DomainResult<StreamId> {
        for _ in 0..self.plan_new_stream(document.retained_bytes())?.streams {
            self.evict_oldest_finished();
        }

        let stream = Stream::with_document(
            self.id,
            document,
            self.config.default_stream_config.clone(),
            Arc::clone(&self.time_provider),
        );
        let stream_id = stream.id();

        self.streams.insert(stream);
        self.stats.total_streams += 1;
        self.stats.active_streams += 1;
        self.update_timestamp();

        self.add_event(DomainEvent::StreamCreated {
            session_id: self.id,
            stream_id,
            timestamp: self.time_provider.now(),
        });

        Ok(stream_id)
    }

    /// What a new stream of `bytes` would retire, or why the session refuses
    /// it. Changes nothing, so a repository can ask before it makes room.
    pub(crate) fn plan_new_stream(&self, bytes: usize) -> DomainResult<Retirement> {
        self.ensure_active()?;

        let max_streams = self.config.max_concurrent_streams.get();
        if self.stats.active_streams >= max_streams as u64 {
            return Err(DomainError::TooManyStreams(format!(
                "Maximum {max_streams} concurrent streams exceeded"
            )));
        }
        if bytes > MAX_SESSION_RETAINED_BYTES {
            return Err(DomainError::InvalidInput(format!(
                "Document needs {bytes} bytes, above the {MAX_SESSION_RETAINED_BYTES} \
                 a session may retain"
            )));
        }

        let mut excess = self
            .retained_bytes()
            .saturating_add(bytes)
            .saturating_sub(MAX_SESSION_RETAINED_BYTES);
        let mut retired = Retirement {
            streams: 0,
            bytes: 0,
        };
        for &stream_id in &self.finished_streams {
            if excess == 0 {
                break;
            }
            let freed = self
                .streams
                .get(stream_id)
                .map_or(0, Stream::retained_bytes);
            excess = excess.saturating_sub(freed);
            retired.streams += 1;
            retired.bytes += freed;
        }
        if excess > 0 {
            return Err(DomainError::TooManyStreams(format!(
                "Active streams leave no room for {bytes} of the \
                 {MAX_SESSION_RETAINED_BYTES} bytes a session may retain"
            )));
        }
        Ok(retired)
    }

    /// Create a stream and, if provided, apply a custom [`StreamConfig`] to
    /// it — as a single atomic domain operation.
    ///
    /// Equivalent to calling [`Self::create_stream`] followed by
    /// [`Self::update_stream_config`], but combined so a repository-level
    /// atomic update (which mutates the stored session in place and has no
    /// transactional rollback) never has to reason about two independently
    /// fallible calls. In practice the second call cannot fail here: a
    /// freshly created stream is always in
    /// [`StreamState::Preparing`],
    /// which [`Stream::is_active`](crate::domain::entities::Stream::is_active)
    /// treats as active — the only condition `update_stream_config` checks —
    /// and nothing else can run between the two calls within one `&mut self`
    /// invocation.
    pub fn create_stream_with_config(
        &mut self,
        document: SourceDocument,
        config: Option<StreamConfig>,
    ) -> DomainResult<StreamId> {
        let stream_id = self.insert_stream(document)?;
        if let Some(config) = config {
            let result = self.update_stream_config(stream_id, config);
            debug_assert!(
                result.is_ok(),
                "update_stream_config failed immediately after create_stream: a freshly \
                 created stream is always Preparing, which is_active() treats as active — \
                 the only condition update_stream_config checks. If this fires, that \
                 invariant broke, and callers relying on this method's atomicity (e.g. a \
                 repository committing the mutation in place with no rollback) may now be \
                 left with a created-but-unconfigured stream on error."
            );
            result?;
        }
        Ok(stream_id)
    }

    /// Start streaming for a specific stream
    pub fn start_stream(&mut self, stream_id: StreamId) -> DomainResult<()> {
        self.ensure_active()?;
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        stream.start_streaming()?;
        self.update_timestamp();

        self.add_event(DomainEvent::StreamStarted {
            session_id: self.id,
            stream_id,
            timestamp: self.time_provider.now(),
        });

        Ok(())
    }

    /// Complete a specific stream
    pub fn complete_stream(&mut self, stream_id: StreamId) -> DomainResult<()> {
        self.ensure_active()?;
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        stream.complete()?;
        let duration = stream.duration();
        self.record_completion(stream_id, duration);

        Ok(())
    }

    /// Fail a specific stream
    pub fn fail_stream(&mut self, stream_id: StreamId, error: String) -> DomainResult<()> {
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        stream.fail(error.clone())?;

        self.stats.failed_streams += 1;
        self.update_timestamp();
        self.add_event(DomainEvent::StreamFailed {
            session_id: self.id,
            stream_id,
            error,
            timestamp: self.time_provider.now(),
        });
        self.retire_stream(stream_id);

        Ok(())
    }

    /// Cancel an active stream, releasing its slot.
    ///
    /// Allowed on an expired session so that a client can still clean up.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::StreamNotFound`] for an unknown stream and
    /// [`DomainError::InvalidStateTransition`] for a finished one.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::value_objects::JsonData;
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// session.activate().unwrap();
    /// let stream_id = session.create_stream(JsonData::Null).unwrap();
    /// session.cancel_stream(stream_id).unwrap();
    /// assert_eq!(session.stats().active_streams, 0);
    /// assert!(session.cancel_stream(stream_id).is_err());
    /// ```
    pub fn cancel_stream(&mut self, stream_id: StreamId) -> DomainResult<()> {
        let mut stream = self
            .streams
            .get_mut(stream_id)
            .ok_or_else(|| DomainError::StreamNotFound(stream_id.to_string()))?;

        stream.cancel()?;

        self.update_timestamp();
        self.add_stream_cancelled_event(stream_id);
        self.retire_stream(stream_id);

        Ok(())
    }

    /// Close session gracefully
    pub fn close(&mut self) -> DomainResult<()> {
        match self.state {
            // `Expired` without `completed_at` is a decoded session that was
            // never closed.
            SessionState::Active | SessionState::Expired if self.completed_at.is_none() => {
                self.state = SessionState::Closing;

                // Close all active streams
                let active_stream_ids: Vec<_> = self
                    .streams
                    .iter()
                    .filter(|(_, stream)| stream.is_active())
                    .map(|(id, _)| id)
                    .collect();

                for stream_id in active_stream_ids {
                    let Some(mut stream) = self.streams.get_mut(stream_id) else {
                        continue;
                    };
                    stream.cancel()?;
                    self.add_stream_cancelled_event(stream_id);
                    self.retire_stream(stream_id);
                }

                self.state = SessionState::Completed;
                self.completed_at = Some(self.time_provider.now());
                self.update_timestamp();

                self.add_event(DomainEvent::SessionClosed {
                    session_id: self.id,
                    timestamp: self.time_provider.now(),
                });

                Ok(())
            }
            _ => Err(DomainError::InvalidStateTransition(format!(
                "Cannot close session from state: {:?}",
                self.state
            ))),
        }
    }

    /// Extends the session expiry by `additional`.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidStateTransition`] if the session has
    /// already expired and [`DomainError::InvalidInput`] if the new expiry is
    /// not representable.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::{SessionTimeout, StreamSession};
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    ///
    /// let mut session = StreamSession::new(SessionConfig::default());
    /// let before = session.expires_at();
    /// session.extend_timeout(SessionTimeout::try_from(60u64).unwrap()).unwrap();
    /// assert!(session.expires_at() > before);
    /// ```
    pub fn extend_timeout(&mut self, additional: SessionTimeout) -> DomainResult<()> {
        if self.is_expired() {
            return Err(DomainError::InvalidStateTransition(
                "Cannot extend timeout for expired session".to_string(),
            ));
        }

        self.expires_at = self
            .expires_at
            .checked_add(additional.as_signed_duration())
            .map_err(|_| DomainError::InvalidInput("session expiry overflow".to_string()))?;
        self.update_timestamp();

        self.add_event(DomainEvent::SessionTimeoutExtended {
            session_id: self.id,
            additional: additional.as_duration(),
            new_expires_at: self.expires_at,
            timestamp: self.time_provider.now(),
        });

        Ok(())
    }

    /// Replace the client metadata.
    pub fn set_client(&mut self, client: ClientInfo) {
        self.client = client;
        self.update_timestamp();
    }

    /// Get pending domain events
    pub fn pending_events(&self) -> &VecDeque<DomainEvent> {
        &self.pending_events
    }

    /// Take all pending events (clears the queue)
    pub fn take_events(&mut self) -> VecDeque<DomainEvent> {
        std::mem::take(&mut self.pending_events)
    }

    /// Check session health
    pub fn health_check(&self) -> SessionHealth {
        let active_count = self.streams.values().filter(|s| s.is_active()).count();
        let failed_count = self
            .streams
            .values()
            .filter(|s| {
                matches!(
                    s.state(),
                    crate::domain::entities::stream::StreamState::Failed
                )
            })
            .count();

        SessionHealth {
            is_healthy: self.is_active() && failed_count == 0,
            active_streams: active_count,
            failed_streams: failed_count,
            is_expired: self.is_expired(),
            uptime_seconds: self
                .time_provider
                .now()
                .duration_since(self.created_at)
                .as_secs(),
        }
    }

    fn ensure_active(&self) -> DomainResult<()> {
        if self.is_active() {
            Ok(())
        } else {
            Err(DomainError::InvalidSessionState(
                "Session is not active".to_string(),
            ))
        }
    }

    /// Statistics and event of a stream that just completed successfully.
    fn record_completion(&mut self, stream_id: StreamId, duration: Option<jiff::SignedDuration>) {
        self.stats.completed_streams += 1;

        // Update running arithmetic mean via Welford's incremental formula.
        // `completed_streams` was already incremented above, so it is the
        // sample count including this stream.
        if let Some(duration) = duration {
            let duration_ms = duration.as_millis() as f64;
            self.stats.average_stream_duration_ms += (duration_ms
                - self.stats.average_stream_duration_ms)
                / self.stats.completed_streams as f64;

            // Fixed-alpha (0.5) EMA for the recency-sensitive companion metric
            // (see #458). Seeded with the first observed duration rather than
            // blended against a zeroed default, matching the lifetime mean's
            // own first-sample behavior above.
            const RECENT_AVG_ALPHA: f64 = 0.5;
            self.stats.recent_avg_duration_ms = if self.stats.completed_streams == 1 {
                duration_ms
            } else {
                RECENT_AVG_ALPHA * duration_ms
                    + (1.0 - RECENT_AVG_ALPHA) * self.stats.recent_avg_duration_ms
            };
        }

        self.update_timestamp();
        self.add_event(DomainEvent::StreamCompleted {
            session_id: self.id,
            stream_id,
            timestamp: self.time_provider.now(),
        });
        self.retire_stream(stream_id);
    }

    fn evict_oldest_finished(&mut self) {
        let Some(oldest) = self.finished_streams.pop_front() else {
            return;
        };
        self.streams.remove(oldest);
        self.add_event(DomainEvent::StreamEvicted {
            session_id: self.id,
            stream_id: oldest,
            timestamp: self.time_provider.now(),
        });
    }

    /// Release the slot of a stream that just finished and enforce
    /// [`MAX_FINISHED_STREAMS_PER_SESSION`] in finish order.
    fn retire_stream(&mut self, stream_id: StreamId) {
        self.stats.active_streams = self.stats.active_streams.saturating_sub(1);
        self.finished_streams.push_back(stream_id);
        while self.finished_streams.len() > MAX_FINISHED_STREAMS_PER_SESSION {
            self.evict_oldest_finished();
        }
    }

    /// Private helper: Add domain event
    fn add_event(&mut self, event: DomainEvent) {
        self.pending_events.push_back(event);
    }

    /// Private helper: Record that a stream was cancelled by the session
    fn add_stream_cancelled_event(&mut self, stream_id: StreamId) {
        self.add_event(DomainEvent::StreamCancelled {
            session_id: self.id,
            stream_id,
            timestamp: self.time_provider.now(),
        });
    }

    /// Private helper: Update timestamp
    fn update_timestamp(&mut self) {
        self.updated_at = self.time_provider.now();
    }
}

/// The oldest finished streams that make room for a new one.
pub(crate) struct Retirement {
    /// How many there are.
    pub(crate) streams: usize,
    /// What they retain.
    pub(crate) bytes: usize,
}

/// Session health information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionHealth {
    /// Aggregate health flag derived from rates and recent activity.
    pub is_healthy: bool,
    /// Number of streams currently in an active state.
    pub active_streams: usize,
    /// Number of streams that have terminated with an error.
    pub failed_streams: usize,
    /// Whether the session has passed its expiry instant.
    pub is_expired: bool,
    /// Seconds elapsed since the session was created.
    pub uptime_seconds: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::assert_matches;

    /// A document charged for `mib` MiB whose memory is reserved and never
    /// touched.
    fn reserved_document(mib: usize) -> JsonData {
        JsonData::String(String::with_capacity(mib << 20))
    }

    fn completed_stream(session: &mut StreamSession, mib: usize) -> StreamId {
        let stream_id = session.create_stream(reserved_document(mib)).unwrap();
        session.start_stream(stream_id).unwrap();
        session.complete_stream(stream_id).unwrap();
        stream_id
    }

    #[test]
    fn test_oldest_finished_streams_make_room_for_a_new_one() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let oldest = completed_stream(&mut session, 30);
        let newer = completed_stream(&mut session, 30);
        completed_stream(&mut session, 30);
        session.take_events();

        let added = session.create_stream(reserved_document(30)).unwrap();

        assert!(session.stream(oldest).is_none());
        assert!(session.stream(newer).is_some());
        assert!(session.stream(added).is_some());
        assert!(session.retained_bytes() <= MAX_SESSION_RETAINED_BYTES);
        assert_matches!(
            session.take_events().front(),
            Some(DomainEvent::StreamEvicted { stream_id, .. }) if *stream_id == oldest
        );
    }

    #[test]
    fn test_refused_stream_leaves_the_session_unchanged() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let finished = completed_stream(&mut session, 30);
        for _ in 0..2 {
            session.create_stream(reserved_document(30)).unwrap();
        }
        session.take_events();
        let retained = session.retained_bytes();

        let too_large = session.create_stream(reserved_document(100));
        let no_room = session.create_stream(reserved_document(30));

        assert_matches!(too_large, Err(DomainError::InvalidInput(_)));
        assert_matches!(no_room, Err(DomainError::TooManyStreams(_)));
        assert!(session.stream(finished).is_some());
        assert_eq!(session.retained_bytes(), retained);
        assert!(session.take_events().is_empty());
    }

    #[test]
    fn test_session_creation_and_activation() {
        let mut session = StreamSession::new(SessionConfig::default());

        assert_eq!(session.state(), &SessionState::Initializing);
        assert!(!session.is_active());

        assert!(session.activate().is_ok());
        assert_eq!(session.state(), &SessionState::Active);
        assert!(session.is_active());
    }

    #[test]
    fn test_stream_management() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let mut map = HashMap::new();
        map.insert("test".to_string(), JsonData::String("data".to_string()));
        let source_data = JsonData::Object(map);

        // Create stream
        let stream_id = session.create_stream(source_data).unwrap();
        assert_eq!(session.streams().len(), 1);
        assert_eq!(session.stats().total_streams, 1);
        assert_eq!(session.stats().active_streams, 1);

        // Start stream
        assert!(session.start_stream(stream_id).is_ok());

        // Complete stream
        assert!(session.complete_stream(stream_id).is_ok());
        assert_eq!(session.stats().active_streams, 0);
        assert_eq!(session.stats().completed_streams, 1);
    }

    #[test]
    fn test_create_stream_with_config_none_behaves_like_create_stream() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let stream_id = session
            .create_stream_with_config(JsonData::String("test".to_string()).into(), None)
            .unwrap();

        assert_eq!(session.streams().len(), 1);
        assert_eq!(session.stats().total_streams, 1);
        assert_eq!(session.stats().active_streams, 1);
        assert!(session.stream(stream_id).is_some());
    }

    #[test]
    fn test_create_stream_with_config_applies_custom_config() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let custom_config = StreamConfig {
            priority_rules: HashMap::from([("id".to_string(), Priority::CRITICAL)]),
        };

        let stream_id = session
            .create_stream_with_config(
                JsonData::String("test".to_string()).into(),
                Some(custom_config.clone()),
            )
            .unwrap();

        assert_eq!(
            session.stream(stream_id).unwrap().config().priority_rules,
            custom_config.priority_rules
        );
    }

    #[test]
    fn test_average_stream_duration_single_stream_equals_its_duration() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let mut map = HashMap::new();
        map.insert("test".to_string(), JsonData::String("data".to_string()));
        let source_data = JsonData::Object(map);

        let stream_id = session.create_stream(source_data).unwrap();
        assert!(session.start_stream(stream_id).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(15));
        assert!(session.complete_stream(stream_id).is_ok());

        let d1 = session.stream(stream_id).unwrap().duration().unwrap();
        let d1_ms = d1.as_millis() as f64;

        // A single sample's running mean must equal the sample itself, not
        // the old EMA result of `duration_ms / 2.0`. Exact `f64` equality is
        // safe here only because `num_milliseconds()` yields small whole
        // integers with no rounding error, not because float comparison is
        // generally safe in this codebase.
        assert_eq!(session.stats().average_stream_duration_ms, d1_ms);
    }

    #[test]
    fn test_average_stream_duration_two_streams_is_true_arithmetic_mean() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let mut map = HashMap::new();
        map.insert("test".to_string(), JsonData::String("data".to_string()));
        let source_data = JsonData::Object(map);

        let stream_id_1 = session.create_stream(source_data.clone()).unwrap();
        assert!(session.start_stream(stream_id_1).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(15));
        assert!(session.complete_stream(stream_id_1).is_ok());
        let d1_ms = session
            .stream(stream_id_1)
            .unwrap()
            .duration()
            .unwrap()
            .as_millis() as f64;

        let stream_id_2 = session.create_stream(source_data).unwrap();
        assert!(session.start_stream(stream_id_2).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(session.complete_stream(stream_id_2).is_ok());
        let d2_ms = session
            .stream(stream_id_2)
            .unwrap()
            .duration()
            .unwrap()
            .as_millis() as f64;

        // The true arithmetic mean of two samples, not the old EMA result
        // (which would weigh the second sample by 0.5 regardless of history).
        // Exact `f64` equality is safe here only because both samples are
        // small whole millisecond integers, not because float comparison is
        // generally safe in this codebase.
        assert_eq!(
            session.stats().average_stream_duration_ms,
            (d1_ms + d2_ms) / 2.0
        );
    }

    #[test]
    fn test_recent_avg_duration_seeded_with_first_sample() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let stream_id = session
            .create_stream(JsonData::String("test".to_string()))
            .unwrap();
        assert!(session.start_stream(stream_id).is_ok());
        std::thread::sleep(std::time::Duration::from_millis(15));
        assert!(session.complete_stream(stream_id).is_ok());

        let d1_ms = session
            .stream(stream_id)
            .unwrap()
            .duration()
            .unwrap()
            .as_millis() as f64;

        // The first sample seeds the EMA directly, mirroring the lifetime
        // mean's own first-sample behavior — the two fields agree until a
        // second sample arrives.
        assert_eq!(session.stats().recent_avg_duration_ms, d1_ms);
        assert_eq!(
            session.stats().recent_avg_duration_ms,
            session.stats().average_stream_duration_ms
        );
    }

    #[test]
    fn test_recent_avg_duration_applies_fixed_alpha_ema_and_diverges_from_lifetime_mean() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        // Deliberately non-uniform sleeps so the fixed-alpha EMA (which
        // decays older samples) and the lifetime arithmetic mean (which
        // never decays) diverge.
        let mut durations_ms = Vec::new();
        for sleep_ms in [10, 10, 100] {
            let stream_id = session
                .create_stream(JsonData::String("test".to_string()))
                .unwrap();
            assert!(session.start_stream(stream_id).is_ok());
            std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
            assert!(session.complete_stream(stream_id).is_ok());
            durations_ms.push(
                session
                    .stream(stream_id)
                    .unwrap()
                    .duration()
                    .unwrap()
                    .as_millis() as f64,
            );
        }

        const ALPHA: f64 = 0.5;
        let mut expected_ema = durations_ms[0];
        for &d in &durations_ms[1..] {
            expected_ema = ALPHA * d + (1.0 - ALPHA) * expected_ema;
        }

        assert_eq!(session.stats().recent_avg_duration_ms, expected_ema);
        assert_ne!(
            session.stats().recent_avg_duration_ms,
            session.stats().average_stream_duration_ms
        );
    }

    #[test]
    fn test_create_stream_patch_frames_tracks_total_bytes() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let source_data: JsonData = serde_json::json!({
            "id": "abc-123",
            "name": "Alice",
            "bio": "a".repeat(500),
            "items": [1, 2, 3, 4, 5]
        })
        .into();

        let stream_id = session.create_stream(source_data).unwrap();
        assert!(session.start_stream(stream_id).is_ok());
        assert_eq!(session.stats().total_bytes, 0);

        let frames = generate(&mut session, stream_id);
        assert!(!frames.is_empty());

        let expected_bytes: u64 = frames.iter().map(|f| f.estimated_size() as u64).sum();
        assert_eq!(session.stats().total_bytes, expected_bytes);
        assert!(session.stats().total_bytes > 0);

        // A smaller payload must accumulate proportionally fewer bytes.
        let mut small_session = StreamSession::new(SessionConfig::default());
        assert!(small_session.activate().is_ok());
        let small_data: JsonData = serde_json::json!({ "id": "x" }).into();
        let small_stream_id = small_session.create_stream(small_data).unwrap();
        assert!(small_session.start_stream(small_stream_id).is_ok());
        generate(&mut small_session, small_stream_id);

        assert!(session.stats().total_bytes > small_session.stats().total_bytes);
    }

    fn generate(session: &mut StreamSession, stream_id: StreamId) -> Vec<Frame> {
        let plan = session
            .plan_stream_frames(stream_id, Priority::BACKGROUND)
            .unwrap();
        session
            .commit_stream_frames(stream_id, plan, std::num::NonZeroUsize::new(16).unwrap())
            .unwrap()
    }

    /// The commit runs under a lock the plan did not hold, so it must refuse a
    /// stream that finished in between (#457).
    #[test]
    fn test_commit_stream_frames_rejects_stream_completed_since_planning() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let stream_id = session
            .create_stream(JsonData::String("test".to_string()))
            .unwrap();
        session.start_stream(stream_id).unwrap();
        let plan = session
            .plan_stream_frames(stream_id, Priority::BACKGROUND)
            .unwrap();

        session.complete_stream(stream_id).unwrap();

        let result =
            session.commit_stream_frames(stream_id, plan, std::num::NonZeroUsize::new(16).unwrap());
        assert_matches!(result, Err(DomainError::InvalidStreamState(_)));
    }

    #[test]
    fn test_commit_stream_frames_rejects_plan_of_another_stream() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let first = session.create_stream(JsonData::Null).unwrap();
        let second = session.create_stream(JsonData::Null).unwrap();
        session.start_stream(first).unwrap();
        session.start_stream(second).unwrap();
        let plan = session
            .plan_stream_frames(first, Priority::BACKGROUND)
            .unwrap();

        let result =
            session.commit_stream_frames(second, plan, std::num::NonZeroUsize::new(16).unwrap());
        assert_matches!(result, Err(DomainError::InvariantViolation(_)));
    }

    #[test]
    fn test_is_evictable_after_the_grace_of_an_ended_session_without_live_claims() {
        struct Clock(std::sync::atomic::AtomicI64);
        impl TimeProvider for Clock {
            fn now(&self) -> Timestamp {
                Timestamp::from_second(self.0.load(std::sync::atomic::Ordering::Relaxed)).unwrap()
            }
        }
        let clock = Arc::new(Clock(0.into()));
        let set = |second| clock.0.store(second, std::sync::atomic::Ordering::Relaxed);
        let grace = Duration::from_mins(5);
        let hour = 3600;

        let mut expired =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        expired.activate().unwrap();
        let stream_id = expired.create_stream(JsonData::Null).unwrap();
        expired.start_stream(stream_id).unwrap();
        let claimed_at = Instant::now();
        expired.claim_delivery(stream_id, claimed_at).unwrap();
        let mut closed = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        closed.activate().unwrap();
        closed.close().unwrap();

        assert!(!expired.is_evictable(Duration::ZERO, claimed_at));
        assert!(closed.is_evictable(Duration::ZERO, claimed_at));
        assert!(!closed.is_evictable(grace, claimed_at));

        set(hour + 299);
        assert!(closed.is_evictable(grace, claimed_at));
        assert!(expired.is_expired());
        let lease_over = claimed_at + Duration::from_mins(1);
        assert!(!expired.is_evictable(grace, lease_over));
        set(hour + 300);
        assert!(expired.is_evictable(grace, lease_over));
        assert!(
            !expired.is_evictable(Duration::ZERO, claimed_at),
            "a delivery in flight keeps the session"
        );
    }

    #[test]
    fn test_eviction_raises_event_for_longest_finished_stream() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let finish = |session: &mut StreamSession| {
            let id = session.create_stream(JsonData::Null).unwrap();
            session.cancel_stream(id).unwrap();
            id
        };
        let first = finish(&mut session);
        for _ in 1..MAX_FINISHED_STREAMS_PER_SESSION {
            finish(&mut session);
        }
        session.take_events();

        finish(&mut session);

        assert_matches!(
            session.take_events().back(),
            Some(DomainEvent::StreamEvicted { stream_id, .. }) if *stream_id == first
        );
        assert!(session.stream(first).is_none());
    }

    #[test]
    fn test_decode_rejects_active_stream_counter_disagreeing_with_streams() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        session.create_stream(JsonData::Null).unwrap();
        let mut value = serde_json::to_value(&session).unwrap();
        value["stats"]["active_streams"] = serde_json::json!(0);

        assert!(serde_json::from_value::<StreamSession>(value).is_err());
    }

    #[test]
    fn test_every_finishing_path_releases_source_data() {
        let finishes: [fn(&mut StreamSession, StreamId); 5] = [
            |s, id| s.complete_stream(id).unwrap(),
            |s, id| s.cancel_stream(id).unwrap(),
            |s, id| s.fail_stream(id, "boom".to_string()).unwrap(),
            |s, _| s.close().unwrap(),
            |s, id| drop(generate(s, id)),
        ];
        for finish in finishes {
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            let id = session.create_stream(JsonData::Null).unwrap();
            session.start_stream(id).unwrap();

            finish(&mut session, id);

            assert!(session.stream(id).unwrap().source_data().is_none());
        }
    }

    #[test]
    fn test_decode_rejects_finish_order_disagreeing_with_streams() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let id = session.create_stream(JsonData::Null).unwrap();
        session.cancel_stream(id).unwrap();
        let mut value = serde_json::to_value(&session).unwrap();
        value["finished_streams"] = serde_json::json!([]);

        assert!(serde_json::from_value::<StreamSession>(value).is_err());
    }

    #[test]
    fn test_concurrent_stream_limit() {
        let config = SessionConfig {
            max_concurrent_streams: MaxConcurrentStreams::try_from(2usize).unwrap(),
            ..Default::default()
        };
        let mut session = StreamSession::new(config);
        assert!(session.activate().is_ok());

        let source_data = JsonData::Object(HashMap::new());

        // Create max streams
        assert!(session.create_stream(source_data.clone()).is_ok());
        assert!(session.create_stream(source_data.clone()).is_ok());

        // Should fail to create third stream
        assert!(session.create_stream(source_data).is_err());
    }

    #[test]
    fn test_session_expiration() {
        let config = SessionConfig {
            session_timeout: SessionTimeout::try_from(1u64).unwrap(),
            ..Default::default()
        };
        let session = StreamSession::new(config);

        // Session should not be expired immediately
        assert!(!session.is_expired());

        // Would need to sleep for 1+ seconds to test expiration in real scenario
        // For unit test, we verify the expiration logic exists
        assert!(session.expires_at > session.created_at);
    }

    #[test]
    fn test_decode_rejects_stream_owned_by_another_session() {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let stream_id = session.create_stream(JsonData::Null).unwrap();
        let mut value = serde_json::to_value(&session).unwrap();
        value["streams"][stream_id.as_uuid().to_string()]["session_id"] =
            serde_json::json!(SessionId::new().as_uuid().to_string());

        assert!(serde_json::from_value::<StreamSession>(value).is_err());
    }

    #[test]
    fn test_wire_roundtrip_preserves_every_field() {
        const WIRE_KEYS: [&str; 15] = [
            "id",
            "owner",
            "state",
            "config",
            "stats",
            "created_at",
            "updated_at",
            "expires_at",
            "completed_at",
            "streams",
            "finished_streams",
            "pending_events",
            "client_info",
            "user_agent",
            "ip_address",
        ];

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        session.create_stream(JsonData::Null).unwrap();
        session.set_client(ClientInfo {
            label: Some("client".into()),
            user_agent: Some("agent".into()),
            ip: Some(std::net::Ipv4Addr::LOCALHOST.into()),
        });
        session.close().unwrap();

        let value = serde_json::to_value(&session).unwrap();
        assert!(!value["finished_streams"].as_array().unwrap().is_empty());
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), WIRE_KEYS.len());
        for key in WIRE_KEYS {
            assert!(!object[key].is_null(), "{key} must be populated");
        }
        assert!(!object["streams"].as_object().unwrap().is_empty());
        assert!(!object["pending_events"].as_array().unwrap().is_empty());

        let decoded: StreamSession = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&decoded).unwrap(), value);
    }

    #[test]
    fn test_timeout_rejects_out_of_range_seconds() {
        assert!(SessionTimeout::try_from(0u64).is_err());
        assert!(SessionTimeout::try_from(MAX_SESSION_TIMEOUT_SECONDS + 1).is_err());
        assert!(SessionTimeout::try_from(u64::MAX).is_err());
        assert!(SessionTimeout::try_from(MAX_SESSION_TIMEOUT_SECONDS).is_ok());
    }

    #[test]
    fn test_domain_events() {
        let mut session = StreamSession::new(SessionConfig::default());

        // Events should be generated for state transitions
        assert!(session.activate().is_ok());
        assert!(!session.pending_events().is_empty());

        let events = session.take_events();
        assert_eq!(events.len(), 1);

        // Events queue should be empty after taking
        assert!(session.pending_events().is_empty());
    }

    #[test]
    fn test_session_health() {
        let mut session = StreamSession::new(SessionConfig::default());
        assert!(session.activate().is_ok());

        let health = session.health_check();
        assert!(health.is_healthy);
        assert_eq!(health.active_streams, 0);
        assert_eq!(health.failed_streams, 0);
        assert!(!health.is_expired);
        assert!(health.uptime_seconds >= 0);
    }
}
