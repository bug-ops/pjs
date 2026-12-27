//! Application layer - Use cases and orchestration
//!
//! Implements CQRS pattern with separate command and query handlers.
//! Orchestrates domain logic and infrastructure concerns.

pub mod commands;
pub mod dto;
pub mod handlers;
pub(crate) mod offload;
pub mod queries;
pub mod shared;

use crate::domain::{
    DomainError,
    value_objects::{SessionId, StreamId},
};

pub use commands::{
    CancelStreamCommand, CloseSessionCommand, CreateSessionCommand, CreateStreamCommand,
    GenerateFramesCommand, StartStreamCommand,
};
pub use queries::{
    AuthorizeSessionAccessQuery, FramesResponse, GetActiveSessionsQuery, GetSessionHealthQuery,
    GetSessionQuery, GetSessionStatsQuery, GetStreamFramesQuery, GetStreamQuery,
    GetSystemStatsQuery, HealthResponse, SearchSessionsQuery, SessionFilters, SessionResponse,
    SessionSortField, SessionStatsResponse, SessionsResponse, SortOrder, StatsScope,
    StreamResponse, SystemStatsResponse,
};
pub use shared::AdjustmentUrgency;

/// Application Result type
pub type ApplicationResult<T> = Result<T, ApplicationError>;

/// Application-specific errors
#[derive(Debug, thiserror::Error)]
pub enum ApplicationError {
    /// Wraps a domain-layer error that bubbled up to the application boundary.
    #[error("Domain error: {0}")]
    Domain(#[from] crate::domain::DomainError),

    /// Input failed validation before any domain logic ran.
    #[error("Validation error: {0}")]
    Validation(String),

    /// Caller is not authorized to perform the requested operation.
    #[error("Authorization error: {0}")]
    Authorization(String),

    /// A concurrent operation conflicted with the current request.
    #[error("Concurrency error: {0}")]
    Concurrency(String),

    /// Requested entity does not exist.
    #[error("Not found: {0}")]
    NotFound(String),

    /// Operation conflicted with the current state of the resource.
    #[error("Conflict: {0}")]
    Conflict(String),

    /// Generic application-layer logic error not covered by other variants.
    #[error("Application logic error: {0}")]
    Logic(String),
}

impl ApplicationError {
    pub(crate) fn session_not_found(session_id: impl std::fmt::Display) -> Self {
        Self::NotFound(format!("Session {session_id} not found"))
    }

    pub(crate) fn stream_not_found(stream_id: impl std::fmt::Display) -> Self {
        Self::NotFound(format!("Stream {stream_id} not found"))
    }
}

/// Maps the error of a repository call on `session_id`, so that an unknown
/// session and an unknown `stream_id` are both [`ApplicationError::NotFound`].
pub(crate) fn lookup_error(
    session_id: SessionId,
    stream_id: Option<StreamId>,
) -> impl FnOnce(DomainError) -> ApplicationError {
    move |error| match (error, stream_id) {
        (DomainError::SessionNotFound(_), _) => ApplicationError::session_not_found(session_id),
        (DomainError::StreamNotFound(_), Some(stream_id)) => {
            ApplicationError::stream_not_found(stream_id)
        }
        (other, _) => ApplicationError::Domain(other),
    }
}
