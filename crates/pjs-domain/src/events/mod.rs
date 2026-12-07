//! Domain events for event sourcing and integration

use crate::value_objects::{SessionId, StreamId};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Session state in its lifecycle
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SessionState {
    /// Session is being initialized
    Initializing,
    /// Session is active with streams
    Active,
    /// Session is gracefully closing
    Closing,
    /// Session completed successfully
    Completed,
    /// Session failed with error
    Failed,
    /// Session outlived its expiry before being closed
    Expired,
}

impl SessionState {
    /// Get string representation without allocation
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionState::Initializing => "Initializing",
            SessionState::Active => "Active",
            SessionState::Closing => "Closing",
            SessionState::Completed => "Completed",
            SessionState::Failed => "Failed",
            SessionState::Expired => "Expired",
        }
    }
}

/// Domain events that represent business-relevant state changes
///
/// # Wire format
///
/// `DomainEvent` is serialized as a JSON object with an `event_type` discriminator
/// (`#[serde(tag = "event_type")]`). Adding a new variant changes the wire format —
/// older deserializers will fail on unknown `event_type` values. The `#[non_exhaustive]`
/// marker prevents downstream Rust crates from breaking on `match` exhaustiveness, but
/// it does not address the wire-format compatibility concern; consumers should be
/// prepared to handle unknown events at the deserialization boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum DomainEvent {
    /// Session was activated and is ready to accept streams
    SessionActivated {
        /// ID of the activated session
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// When the session was activated
        timestamp: Timestamp,
    },

    /// Session was closed gracefully
    SessionClosed {
        /// ID of the closed session
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// When the session was closed
        timestamp: Timestamp,
    },

    /// Session was forcefully closed due to timeout (the only timeout event)
    SessionTimedOut {
        /// ID of the timed out session
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// State the session was in before timeout
        original_state: SessionState,
        /// Configured session lifetime that elapsed; whole seconds on the wire
        #[serde(
            rename = "timeout_duration",
            with = "crate::serde_support::duration_secs"
        )]
        timeout: Duration,
        /// When the timeout occurred
        timestamp: Timestamp,
    },

    /// Session timeout was extended
    SessionTimeoutExtended {
        /// ID of the session with extended timeout
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// Time added to the session lifetime; whole seconds on the wire
        #[serde(
            rename = "additional_seconds",
            with = "crate::serde_support::duration_secs"
        )]
        additional: Duration,
        /// New expiration timestamp
        new_expires_at: Timestamp,
        /// When the extension was applied
        timestamp: Timestamp,
    },

    /// New stream was created in the session
    StreamCreated {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the newly created stream
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the stream was created
        timestamp: Timestamp,
    },

    /// Stream started sending data
    StreamStarted {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the stream that started
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the stream started
        timestamp: Timestamp,
    },

    /// Stream completed successfully
    StreamCompleted {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the completed stream
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the stream completed
        timestamp: Timestamp,
    },

    /// Stream failed with error
    StreamFailed {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the failed stream
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// Error message describing the failure
        error: String,
        /// When the stream failed
        timestamp: Timestamp,
    },

    /// Stream was cancelled
    StreamCancelled {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the cancelled stream
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the stream was cancelled
        timestamp: Timestamp,
    },

    /// A stream was dropped from its session, by the retention bound on
    /// finished streams or by forced expiry; its stored frames are obsolete
    StreamEvicted {
        /// ID of the session that held the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the evicted stream
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the stream was evicted
        timestamp: Timestamp,
    },

    /// Multiple frames were batched for efficient sending
    FramesBatched {
        /// ID of the session containing the frames
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// Number of frames in the batch
        frame_count: usize,
        /// When the batch was created
        timestamp: Timestamp,
    },

    /// Stream configuration was updated
    StreamConfigUpdated {
        /// ID of the session containing the stream
        #[serde(with = "crate::serde_support::session_id")]
        session_id: SessionId,
        /// ID of the stream with updated configuration
        #[serde(with = "crate::serde_support::stream_id")]
        stream_id: StreamId,
        /// When the configuration was updated
        timestamp: Timestamp,
    },
}

/// Distribution of frames by priority level
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PriorityDistribution {
    /// Number of critical priority frames
    pub critical_frames: u64,
    /// Number of high priority frames
    pub high_frames: u64,
    /// Number of medium priority frames
    pub medium_frames: u64,
    /// Number of low priority frames
    pub low_frames: u64,
    /// Number of background priority frames
    pub background_frames: u64,
}

impl PriorityDistribution {
    /// Create new empty distribution
    pub fn new() -> Self {
        Self::default()
    }

    /// Get total frames count
    pub fn total_frames(&self) -> u64 {
        self.critical_frames
            + self.high_frames
            + self.medium_frames
            + self.low_frames
            + self.background_frames
    }

    /// Convert to percentages (0.0-1.0)
    pub fn as_percentages(&self) -> PriorityPercentages {
        let total = self.total_frames() as f64;
        if total == 0.0 {
            return PriorityPercentages::default();
        }

        PriorityPercentages {
            critical: self.critical_frames as f64 / total,
            high: self.high_frames as f64 / total,
            medium: self.medium_frames as f64 / total,
            low: self.low_frames as f64 / total,
            background: self.background_frames as f64 / total,
        }
    }

    /// Convert from count-based version
    pub fn from_counts(
        critical_count: u64,
        high_count: u64,
        medium_count: u64,
        low_count: u64,
        background_count: u64,
    ) -> Self {
        Self {
            critical_frames: critical_count,
            high_frames: high_count,
            medium_frames: medium_count,
            low_frames: low_count,
            background_frames: background_count,
        }
    }
}

/// Priority distribution as percentages (for demos and visualization)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriorityPercentages {
    /// Critical priority percentage (0.0-1.0)
    pub critical: f64,
    /// High priority percentage (0.0-1.0)
    pub high: f64,
    /// Medium priority percentage (0.0-1.0)
    pub medium: f64,
    /// Low priority percentage (0.0-1.0)
    pub low: f64,
    /// Background priority percentage (0.0-1.0)
    pub background: f64,
}

impl Default for PriorityPercentages {
    fn default() -> Self {
        Self {
            critical: 0.0,
            high: 0.0,
            medium: 0.0,
            low: 0.0,
            background: 0.0,
        }
    }
}

/// Discriminant of a [`DomainEvent`], without its payload
///
/// One unit variant per `DomainEvent` variant. [`as_str`](Self::as_str) returns the
/// serde `event_type` tag of the serialized event, so queries can key on a closed set
/// instead of strings.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::events::{DomainEvent, DomainEventKind};
/// use pjson_rs_domain::value_objects::SessionId;
///
/// let event = DomainEvent::SessionActivated {
///     session_id: SessionId::new(),
///     timestamp: jiff::Timestamp::now(),
/// };
/// assert_eq!(event.kind(), DomainEventKind::SessionActivated);
/// assert_eq!(event.kind().as_str(), "session_activated");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DomainEventKind {
    /// See [`DomainEvent::SessionActivated`]
    SessionActivated,
    /// See [`DomainEvent::SessionClosed`]
    SessionClosed,
    /// See [`DomainEvent::SessionTimedOut`]
    SessionTimedOut,
    /// See [`DomainEvent::SessionTimeoutExtended`]
    SessionTimeoutExtended,
    /// See [`DomainEvent::StreamCreated`]
    StreamCreated,
    /// See [`DomainEvent::StreamStarted`]
    StreamStarted,
    /// See [`DomainEvent::StreamCompleted`]
    StreamCompleted,
    /// See [`DomainEvent::StreamFailed`]
    StreamFailed,
    /// See [`DomainEvent::StreamCancelled`]
    StreamCancelled,
    /// See [`DomainEvent::StreamEvicted`]
    StreamEvicted,
    /// See [`DomainEvent::FramesBatched`]
    FramesBatched,
    /// See [`DomainEvent::StreamConfigUpdated`]
    StreamConfigUpdated,
}

impl DomainEventKind {
    /// The serde `event_type` tag of events of this kind
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SessionActivated => "session_activated",
            Self::SessionClosed => "session_closed",
            Self::SessionTimedOut => "session_timed_out",
            Self::SessionTimeoutExtended => "session_timeout_extended",
            Self::StreamCreated => "stream_created",
            Self::StreamStarted => "stream_started",
            Self::StreamCompleted => "stream_completed",
            Self::StreamFailed => "stream_failed",
            Self::StreamCancelled => "stream_cancelled",
            Self::StreamEvicted => "stream_evicted",
            Self::FramesBatched => "frames_batched",
            Self::StreamConfigUpdated => "stream_config_updated",
        }
    }
}

impl DomainEvent {
    /// Get the session ID associated with this event
    pub fn session_id(&self) -> SessionId {
        match self {
            Self::SessionActivated { session_id, .. } => *session_id,
            Self::SessionClosed { session_id, .. } => *session_id,
            Self::StreamCreated { session_id, .. } => *session_id,
            Self::StreamStarted { session_id, .. } => *session_id,
            Self::StreamCompleted { session_id, .. } => *session_id,
            Self::StreamFailed { session_id, .. } => *session_id,
            Self::StreamCancelled { session_id, .. } => *session_id,
            Self::StreamEvicted { session_id, .. } => *session_id,
            Self::FramesBatched { session_id, .. } => *session_id,
            Self::StreamConfigUpdated { session_id, .. } => *session_id,
            Self::SessionTimedOut { session_id, .. } => *session_id,
            Self::SessionTimeoutExtended { session_id, .. } => *session_id,
        }
    }

    /// Get the stream ID if this is a stream-specific event
    pub fn stream_id(&self) -> Option<StreamId> {
        match self {
            Self::StreamCreated { stream_id, .. } => Some(*stream_id),
            Self::StreamStarted { stream_id, .. } => Some(*stream_id),
            Self::StreamCompleted { stream_id, .. } => Some(*stream_id),
            Self::StreamFailed { stream_id, .. } => Some(*stream_id),
            Self::StreamCancelled { stream_id, .. } => Some(*stream_id),
            Self::StreamEvicted { stream_id, .. } => Some(*stream_id),
            Self::StreamConfigUpdated { stream_id, .. } => Some(*stream_id),
            Self::SessionActivated { .. }
            | Self::SessionClosed { .. }
            | Self::SessionTimedOut { .. }
            | Self::SessionTimeoutExtended { .. }
            | Self::FramesBatched { .. } => None,
        }
    }

    /// Get the timestamp of this event
    pub fn timestamp(&self) -> Timestamp {
        match self {
            Self::SessionActivated { timestamp, .. } => *timestamp,
            Self::SessionClosed { timestamp, .. } => *timestamp,
            Self::StreamCreated { timestamp, .. } => *timestamp,
            Self::StreamStarted { timestamp, .. } => *timestamp,
            Self::StreamCompleted { timestamp, .. } => *timestamp,
            Self::StreamFailed { timestamp, .. } => *timestamp,
            Self::StreamCancelled { timestamp, .. } => *timestamp,
            Self::StreamEvicted { timestamp, .. } => *timestamp,
            Self::FramesBatched { timestamp, .. } => *timestamp,
            Self::StreamConfigUpdated { timestamp, .. } => *timestamp,
            Self::SessionTimedOut { timestamp, .. } => *timestamp,
            Self::SessionTimeoutExtended { timestamp, .. } => *timestamp,
        }
    }

    /// Get the kind of this event
    pub fn kind(&self) -> DomainEventKind {
        match self {
            Self::SessionActivated { .. } => DomainEventKind::SessionActivated,
            Self::SessionClosed { .. } => DomainEventKind::SessionClosed,
            Self::SessionTimedOut { .. } => DomainEventKind::SessionTimedOut,
            Self::SessionTimeoutExtended { .. } => DomainEventKind::SessionTimeoutExtended,
            Self::StreamCreated { .. } => DomainEventKind::StreamCreated,
            Self::StreamStarted { .. } => DomainEventKind::StreamStarted,
            Self::StreamCompleted { .. } => DomainEventKind::StreamCompleted,
            Self::StreamFailed { .. } => DomainEventKind::StreamFailed,
            Self::StreamCancelled { .. } => DomainEventKind::StreamCancelled,
            Self::StreamEvicted { .. } => DomainEventKind::StreamEvicted,
            Self::FramesBatched { .. } => DomainEventKind::FramesBatched,
            Self::StreamConfigUpdated { .. } => DomainEventKind::StreamConfigUpdated,
        }
    }

    /// Get the event type as a string (the serde `event_type` tag)
    pub fn event_type(&self) -> &'static str {
        self.kind().as_str()
    }

    /// Check if this is a critical event that requires immediate attention
    pub fn is_critical(&self) -> bool {
        matches!(
            self,
            Self::StreamFailed { .. } | Self::SessionTimedOut { .. }
        )
    }

    /// Check if this is an error event
    pub fn is_error(&self) -> bool {
        matches!(self, Self::StreamFailed { .. })
    }

    /// Check if this is a completion event
    pub fn is_completion(&self) -> bool {
        matches!(
            self,
            Self::StreamCompleted { .. } | Self::SessionClosed { .. }
        )
    }
}

/// Event sourcing support for storing and retrieving domain events
pub trait EventStore {
    /// Append events to the store
    ///
    /// # Errors
    ///
    /// Returns an error if events cannot be persisted
    fn append_events(&mut self, events: Vec<DomainEvent>) -> Result<(), String>;

    /// Get events for a specific session
    ///
    /// # Errors
    ///
    /// Returns an error if events cannot be retrieved
    fn get_events_for_session(&self, session_id: SessionId) -> Result<Vec<DomainEvent>, String>;

    /// Get events for a specific stream
    ///
    /// # Errors
    ///
    /// Returns an error if events cannot be retrieved
    fn get_events_for_stream(&self, stream_id: StreamId) -> Result<Vec<DomainEvent>, String>;

    /// Get all events since a specific timestamp
    ///
    /// # Errors
    ///
    /// Returns an error if events cannot be retrieved
    fn get_events_since(&self, since: Timestamp) -> Result<Vec<DomainEvent>, String>;
}

/// Simple in-memory event store for testing
#[derive(Debug, Clone, Default)]
pub struct InMemoryEventStore {
    events: Vec<DomainEvent>,
}

impl InMemoryEventStore {
    /// Create a new empty event store
    pub fn new() -> Self {
        Self::default()
    }

    /// Get all events in the store
    pub fn all_events(&self) -> &[DomainEvent] {
        &self.events
    }

    /// Get the total number of events in the store
    pub fn event_count(&self) -> usize {
        self.events.len()
    }
}

impl EventStore for InMemoryEventStore {
    fn append_events(&mut self, mut events: Vec<DomainEvent>) -> Result<(), String> {
        self.events.append(&mut events);
        Ok(())
    }

    fn get_events_for_session(&self, session_id: SessionId) -> Result<Vec<DomainEvent>, String> {
        Ok(self
            .events
            .iter()
            .filter(|e| e.session_id() == session_id)
            .cloned()
            .collect())
    }

    fn get_events_for_stream(&self, stream_id: StreamId) -> Result<Vec<DomainEvent>, String> {
        Ok(self
            .events
            .iter()
            .filter(|e| e.stream_id() == Some(stream_id))
            .cloned()
            .collect())
    }

    fn get_events_since(&self, since: Timestamp) -> Result<Vec<DomainEvent>, String> {
        Ok(self
            .events
            .iter()
            .filter(|e| e.timestamp() > since)
            .cloned()
            .collect())
    }
}

/// Event identifier for tracking and correlation
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EventId(uuid::Uuid);

impl EventId {
    /// Generate new unique event ID
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4())
    }

    /// Create from existing UUID
    pub fn from_uuid(uuid: uuid::Uuid) -> Self {
        Self(uuid)
    }

    /// Get inner UUID
    pub fn inner(&self) -> uuid::Uuid {
        self.0
    }
}

impl std::fmt::Display for EventId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Default for EventId {
    fn default() -> Self {
        Self::new()
    }
}

/// Trait for event subscribers that handle domain events
///
/// The returned future is `Send` and statically dispatched; implementors may
/// write a plain `async fn handle`.
pub trait EventSubscriber {
    /// Handle a domain event
    fn handle(
        &self,
        event: &DomainEvent,
    ) -> impl std::future::Future<Output = crate::DomainResult<()>> + Send;
}

/// Extension methods for DomainEvent
impl DomainEvent {
    /// Alias for [`timestamp`](Self::timestamp).
    pub fn occurred_at(&self) -> Timestamp {
        self.timestamp()
    }

    /// Get event metadata as key-value pairs
    pub fn metadata(&self) -> std::collections::HashMap<String, String> {
        let mut metadata = std::collections::HashMap::new();
        metadata.insert("event_type".to_string(), self.event_type().to_string());
        metadata.insert("session_id".to_string(), self.session_id().to_string());
        metadata.insert("timestamp".to_string(), self.timestamp().to_string());

        if let Some(stream_id) = self.stream_id() {
            metadata.insert("stream_id".to_string(), stream_id.to_string());
        }

        metadata
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value_objects::{SessionId, StreamId};

    #[test]
    fn test_domain_event_properties() {
        let session_id = SessionId::new();
        let stream_id = StreamId::new();
        let timestamp = Timestamp::now();

        let event = DomainEvent::StreamCreated {
            session_id,
            stream_id,
            timestamp,
        };

        assert_eq!(event.session_id(), session_id);
        assert_eq!(event.stream_id(), Some(stream_id));
        assert_eq!(event.timestamp(), timestamp);
        assert_eq!(event.event_type(), "stream_created");
        assert!(!event.is_critical());
        assert!(!event.is_error());
    }

    #[test]
    fn test_critical_events() {
        let session_id = SessionId::new();
        let stream_id = StreamId::new();

        let error_event = DomainEvent::StreamFailed {
            session_id,
            stream_id,
            error: "Connection lost".to_string(),
            timestamp: Timestamp::now(),
        };

        assert!(error_event.is_critical());
        assert!(error_event.is_error());
        assert!(!error_event.is_completion());
    }

    #[test]
    fn test_event_store() {
        let mut store = InMemoryEventStore::new();
        let session_id = SessionId::new();
        let stream_id = StreamId::new();

        let events = vec![
            DomainEvent::SessionActivated {
                session_id,
                timestamp: Timestamp::now(),
            },
            DomainEvent::StreamCreated {
                session_id,
                stream_id,
                timestamp: Timestamp::now(),
            },
        ];

        store
            .append_events(events.clone())
            .expect("Failed to append events to store in test");
        assert_eq!(store.event_count(), 2);

        let session_events = store
            .get_events_for_session(session_id)
            .expect("Failed to retrieve session events in test");
        assert_eq!(session_events.len(), 2);

        let stream_events = store
            .get_events_for_stream(stream_id)
            .expect("Failed to retrieve stream events in test");
        assert_eq!(stream_events.len(), 1);
    }

    #[test]
    fn timeout_events_keep_their_seconds_wire_fields() {
        let timed_out = serde_json::to_value(sample(Kind::SessionTimedOut)).unwrap();
        assert_eq!(timed_out["event_type"], "session_timed_out");
        assert_eq!(timed_out["timeout_duration"], 60);

        let extended = serde_json::to_value(sample(Kind::SessionTimeoutExtended)).unwrap();
        assert_eq!(extended["event_type"], "session_timeout_extended");
        assert_eq!(extended["additional_seconds"], 30);
        let back: DomainEvent = serde_json::from_value(extended.clone()).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), extended);
    }

    #[test]
    fn test_event_serialization() {
        let session_id = SessionId::new();
        let event = DomainEvent::SessionActivated {
            session_id,
            timestamp: Timestamp::now(),
        };

        let serialized = serde_json::to_string(&event).expect("Failed to serialize event in test");
        let deserialized: DomainEvent =
            serde_json::from_str(&serialized).expect("Failed to deserialize event in test");

        assert_eq!(event, deserialized);
    }

    use DomainEventKind as Kind;

    const ALL_KINDS: [Kind; 12] = [
        Kind::SessionActivated,
        Kind::SessionClosed,
        Kind::SessionTimedOut,
        Kind::SessionTimeoutExtended,
        Kind::StreamCreated,
        Kind::StreamStarted,
        Kind::StreamCompleted,
        Kind::StreamFailed,
        Kind::StreamCancelled,
        Kind::FramesBatched,
        Kind::StreamConfigUpdated,
        Kind::StreamEvicted,
    ];

    /// Exhaustive match: a new kind fails to compile here and in `sample`; `ALL_KINDS` must be extended by hand.
    fn kind_position(kind: Kind) -> usize {
        match kind {
            Kind::SessionActivated => 0,
            Kind::SessionClosed => 1,
            Kind::SessionTimedOut => 2,
            Kind::SessionTimeoutExtended => 3,
            Kind::StreamCreated => 4,
            Kind::StreamStarted => 5,
            Kind::StreamCompleted => 6,
            Kind::StreamFailed => 7,
            Kind::StreamCancelled => 8,
            Kind::FramesBatched => 9,
            Kind::StreamConfigUpdated => 10,
            Kind::StreamEvicted => 11,
        }
    }

    fn sample(kind: Kind) -> DomainEvent {
        let session_id = SessionId::new();
        let stream_id = StreamId::new();
        let timestamp = Timestamp::now();
        match kind {
            Kind::SessionActivated => DomainEvent::SessionActivated {
                session_id,
                timestamp,
            },
            Kind::SessionClosed => DomainEvent::SessionClosed {
                session_id,
                timestamp,
            },
            Kind::SessionTimedOut => DomainEvent::SessionTimedOut {
                session_id,
                original_state: SessionState::Active,
                timeout: Duration::from_secs(60),
                timestamp,
            },
            Kind::SessionTimeoutExtended => DomainEvent::SessionTimeoutExtended {
                session_id,
                additional: Duration::from_secs(30),
                new_expires_at: timestamp,
                timestamp,
            },
            Kind::StreamCreated => DomainEvent::StreamCreated {
                session_id,
                stream_id,
                timestamp,
            },
            Kind::StreamStarted => DomainEvent::StreamStarted {
                session_id,
                stream_id,
                timestamp,
            },
            Kind::StreamCompleted => DomainEvent::StreamCompleted {
                session_id,
                stream_id,
                timestamp,
            },
            Kind::StreamFailed => DomainEvent::StreamFailed {
                session_id,
                stream_id,
                error: "boom".to_string(),
                timestamp,
            },
            Kind::StreamEvicted => DomainEvent::StreamEvicted {
                session_id,
                stream_id,
                timestamp,
            },
            Kind::StreamCancelled => DomainEvent::StreamCancelled {
                session_id,
                stream_id,
                timestamp,
            },
            Kind::FramesBatched => DomainEvent::FramesBatched {
                session_id,
                frame_count: 3,
                timestamp,
            },
            Kind::StreamConfigUpdated => DomainEvent::StreamConfigUpdated {
                session_id,
                stream_id,
                timestamp,
            },
        }
    }

    #[test]
    fn test_kind_tag_matches_serde_event_type_for_every_kind() {
        for (index, kind) in ALL_KINDS.into_iter().enumerate() {
            assert_eq!(kind_position(kind), index, "ALL_KINDS order drifted");

            let event = sample(kind);
            let value = serde_json::to_value(&event).expect("Failed to serialize event in test");

            assert_eq!(event.kind(), kind);
            assert_eq!(value["event_type"].as_str(), Some(kind.as_str()));
            assert_eq!(event.event_type(), kind.as_str());
        }
    }
}
