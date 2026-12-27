//! Summaries of sessions and streams, as returned by the query side.
//!
//! A summary holds only fixed-size or capped values, so its encoded size does
//! not depend on the documents, configuration or events of the entity it
//! describes.

use crate::application::dto::{SessionIdDto, StreamIdDto};
use crate::domain::{
    SessionState,
    aggregates::{
        ClientInfo, StreamSession,
        stream_session::{MaxConcurrentStreams, SessionStats},
    },
    entities::{
        Stream,
        stream::{StreamState, StreamStats},
    },
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What the query side reports about a session: identity, lifecycle and
/// counters, without its streams, configuration, events or owner.
///
/// Serialize only: it is a one-way view of the aggregate.
///
/// # Examples
///
/// ```
/// use pjson_rs::application::dto::SessionSummary;
/// use pjson_rs::domain::aggregates::stream_session::{SessionConfig, StreamSession};
///
/// let session = StreamSession::new(SessionConfig::default());
/// let summary = SessionSummary::from(&session);
/// assert_eq!(summary.stream_count, 0);
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    /// Identifier of the session.
    pub id: SessionIdDto,
    /// Effective state, so an expired session reports `Expired`.
    pub state: SessionState,
    /// Most streams the session may have unfinished at once.
    pub max_concurrent_streams: MaxConcurrentStreams,
    /// Counters of the session.
    pub stats: SessionStats,
    /// Number of streams the session retains.
    pub stream_count: usize,
    /// When the session was created.
    pub created_at: Timestamp,
    /// When the session last changed.
    pub updated_at: Timestamp,
    /// When the session expires.
    pub expires_at: Timestamp,
    /// When the session ended, if it has.
    pub completed_at: Option<Timestamp>,
    /// Size-capped metadata about the owning client, encoded inline.
    #[serde(flatten)]
    pub client: ClientInfo,
}

impl From<&StreamSession> for SessionSummary {
    fn from(session: &StreamSession) -> Self {
        Self {
            id: session.id().into(),
            state: session.state().clone(),
            max_concurrent_streams: session.config().max_concurrent_streams,
            stats: session.stats().clone(),
            stream_count: session.streams().len(),
            created_at: session.created_at(),
            updated_at: session.updated_at(),
            expires_at: session.expires_at(),
            completed_at: session.completed_at(),
            client: session.client().clone(),
        }
    }
}

/// What the query side reports about a stream: identity, lifecycle and
/// counters, without its document, configuration or metadata.
///
/// # Examples
///
/// ```
/// use pjson_rs::application::dto::StreamSummary;
/// use pjson_rs::domain::entities::{Stream, stream::StreamState};
/// use pjson_rs::domain::value_objects::{JsonData, SessionId};
///
/// let stream = Stream::new(SessionId::new(), JsonData::Null, Default::default());
/// let summary = StreamSummary::from(&stream);
/// assert_eq!(summary.state, StreamState::Preparing);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamSummary {
    /// Identifier of the stream.
    pub id: StreamIdDto,
    /// Identifier of the parent session.
    pub session_id: SessionIdDto,
    /// Lifecycle state.
    pub state: StreamState,
    /// Counters of the stream.
    pub stats: StreamStats,
    /// When the stream was created.
    pub created_at: Timestamp,
    /// When the stream last changed.
    pub updated_at: Timestamp,
    /// When the stream finished, if it has.
    pub completed_at: Option<Timestamp>,
}

impl From<&Stream> for StreamSummary {
    fn from(stream: &Stream) -> Self {
        Self {
            id: stream.id().into(),
            session_id: stream.session_id().into(),
            state: stream.state().clone(),
            stats: stream.stats().clone(),
            created_at: stream.created_at(),
            updated_at: stream.updated_at(),
            completed_at: stream.completed_at(),
        }
    }
}
