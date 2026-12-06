//! Session lifecycle and query handlers: create, close, fetch, health, list, search, stats.

use crate::domain::aggregates::{ClientInfo, ClientText};
use axum::{
    Json,
    extract::{Path as AxumPath, Query, State},
    http::{StatusCode, header},
};

use crate::{
    application::{
        ApplicationError,
        commands::{CloseSessionCommand, CreateSessionCommand},
        handlers::{CommandHandlerGat, QueryHandlerGat, query_handlers::SessionQueryHandler},
        queries::{
            GetActiveSessionsQuery, GetSessionHealthQuery, GetSessionQuery, GetSessionStatsQuery,
            SearchSessionsQuery, SessionFilters, SessionResponse, SessionStatsResponse,
            SessionsResponse,
        },
    },
    domain::{
        aggregates::stream_session::{MaxConcurrentStreams, SessionConfig, SessionTimeout},
        ports::{EventPublisherGat, StreamRepositoryGat, StreamStoreGat},
        value_objects::SessionId,
    },
    infrastructure::http::axum_adapter::{
        CreateSessionRequest, CreateSessionResponse, PaginationParams, PjsAppState, PjsError,
        SearchSessionsParams, SessionHealthResponse, parse_session_id, parse_session_state,
        parse_sort_field, parse_sort_order,
    },
};

/// Create a new streaming session
pub(crate) async fn create_session<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<CreateSessionRequest>,
) -> Result<Json<CreateSessionResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let session_timeout = request
        .timeout_seconds
        .map_or_else(|| Ok(SessionTimeout::default()), SessionTimeout::try_from)
        .map_err(|e| PjsError::Application(ApplicationError::Validation(e.to_string())))?;
    let max_concurrent_streams = request
        .max_concurrent_streams
        .map_or_else(
            || Ok(MaxConcurrentStreams::default()),
            MaxConcurrentStreams::try_from,
        )
        .map_err(|e| PjsError::Application(ApplicationError::Validation(e.to_string())))?;
    let config = SessionConfig {
        max_concurrent_streams,
        session_timeout,
        default_stream_config: Default::default(),
        metadata: Default::default(),
    };

    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|h| h.to_str().ok())
        .map(ClientText::from);

    let command = CreateSessionCommand {
        config,
        client: ClientInfo {
            label: request.client_info.map(ClientText::from),
            user_agent,
            ip: None,
        },
    };

    let session_id: SessionId = CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    let stored = <SessionQueryHandler<R> as QueryHandlerGat<GetSessionQuery>>::handle(
        &*state.session_query_handler,
        GetSessionQuery {
            session_id: session_id.into(),
        },
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(CreateSessionResponse {
        session_id: session_id.to_string(),
        expires_at: stored.session.expires_at(),
    }))
}

/// Close a session, cancelling its active streams.
pub(crate) async fn close_session<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    AxumPath(session_id): AxumPath<String>,
) -> Result<StatusCode, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let session_id = parse_session_id(session_id)?;

    let command = CloseSessionCommand {
        session_id: session_id.into(),
    };

    CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    Ok(StatusCode::NO_CONTENT)
}

/// Get session information
pub(crate) async fn get_session<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    AxumPath(session_id): AxumPath<String>,
) -> Result<Json<SessionResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let session_id = parse_session_id(session_id)?;

    let query = GetSessionQuery {
        session_id: session_id.into(),
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetSessionQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(response))
}

/// Get session health status
pub(crate) async fn session_health<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    AxumPath(session_id): AxumPath<String>,
) -> Result<Json<SessionHealthResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let session_id = parse_session_id(session_id)?;

    let query = GetSessionHealthQuery {
        session_id: session_id.into(),
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetSessionHealthQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(SessionHealthResponse::from(response.health)))
}

/// List active sessions
pub(crate) async fn list_sessions<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<SessionsResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let query = GetActiveSessionsQuery {
        limit: params.limit,
        offset: params.offset,
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetActiveSessionsQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(response))
}

/// Search sessions with filters and sorting.
pub(crate) async fn search_sessions<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    Query(params): Query<SearchSessionsParams>,
) -> Result<Json<SessionsResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let sort_by = params.sort_by.map(parse_sort_field).transpose()?;
    let sort_order = params.sort_order.map(parse_sort_order).transpose()?;
    let session_state = params.state.map(parse_session_state).transpose()?;
    let query = SearchSessionsQuery {
        filters: SessionFilters {
            state: session_state,
            created_after: None,
            created_before: None,
            client_info: None,
            has_active_streams: None,
        },
        sort_by,
        sort_order,
        limit: params.limit,
        offset: params.offset,
    };
    let response = <SessionQueryHandler<R> as QueryHandlerGat<SearchSessionsQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;
    Ok(Json(response))
}

/// Get statistics for a session
pub(crate) async fn get_session_stats<R, P, S>(
    State(state): State<PjsAppState<R, P, S>>,
    AxumPath(session_id): AxumPath<String>,
) -> Result<Json<SessionStatsResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    S: StreamStoreGat + Send + Sync + 'static,
{
    let session_id = parse_session_id(session_id)?;

    let query = GetSessionStatsQuery {
        session_id: session_id.into(),
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetSessionStatsQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(response))
}
