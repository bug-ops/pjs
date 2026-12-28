//! Session lifecycle and query handlers: create, close, fetch, health, list, search, stats.

use crate::domain::aggregates::{ClientInfo, ClientText};
use axum::{
    Json,
    extract::{Query, State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::Response,
};

use crate::{
    application::{
        ApplicationError,
        commands::{CloseSessionCommand, CreateSessionCommand},
        handlers::{CommandHandlerGat, QueryHandlerGat, query_handlers::SessionQueryHandler},
        queries::{
            GetActiveSessionsQuery, GetSessionHealthQuery, GetSessionQuery, GetSessionStatsQuery,
            SearchSessionsQuery, SessionFilters, SessionStatsResponse,
        },
    },
    domain::{
        aggregates::stream_session::{MaxConcurrentStreams, SessionConfig, SessionTimeout},
        ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
        value_objects::SessionId,
    },
    infrastructure::http::{
        axum_adapter::{
            CreateSessionRequest, CreateSessionResponse, PaginationParams, PjsAppState, PjsError,
            SearchSessionsParams, SessionHealthResponse, parse_session_state, parse_sort_field,
            parse_sort_order,
        },
        extract::{AuthorizedSession, Client, RequestPrincipal},
        request_budget::Budgeted,
    },
};

/// Create a new streaming session
pub(crate) async fn create_session<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    RequestPrincipal(owner): RequestPrincipal,
    headers: axum::http::HeaderMap,
    Budgeted(request): Budgeted<Result<Json<CreateSessionRequest>, JsonRejection>>,
) -> Result<Json<CreateSessionResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let Json(request) = request?;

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
        owner,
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
        expires_at: stored.session.expires_at,
    }))
}

/// Close a session, cancelling its active streams.
pub(crate) async fn close_session<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
) -> Result<StatusCode, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let command = CloseSessionCommand {
        session_id: session_id.into(),
    };

    CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    Ok(StatusCode::NO_CONTENT)
}

/// Get session information
pub(crate) async fn get_session<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    client: Client,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let query = GetSessionQuery {
        session_id: session_id.into(),
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetSessionQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    state
        .response_budget
        .for_client(client)
        .json_response(&response)
}

/// Get session health status
pub(crate) async fn session_health<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
) -> Result<Json<SessionHealthResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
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
pub(crate) async fn list_sessions<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    RequestPrincipal(owner): RequestPrincipal,
    client: Client,
    Query(params): Query<PaginationParams>,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let query = GetActiveSessionsQuery {
        owner,
        limit: params.limit,
        offset: params.offset,
    };

    let response = <SessionQueryHandler<R> as QueryHandlerGat<GetActiveSessionsQuery>>::handle(
        &*state.session_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    state
        .response_budget
        .for_client(client)
        .json_response(&response)
}

/// Search sessions with filters and sorting.
pub(crate) async fn search_sessions<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    RequestPrincipal(owner): RequestPrincipal,
    client: Client,
    Query(params): Query<SearchSessionsParams>,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let sort_by = params.sort_by.map(parse_sort_field).transpose()?;
    let sort_order = params.sort_order.map(parse_sort_order).transpose()?;
    let session_state = params.state.map(parse_session_state).transpose()?;
    let query = SearchSessionsQuery {
        owner,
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
    state
        .response_budget
        .for_client(client)
        .json_response(&response)
}

/// Get statistics for a session
pub(crate) async fn get_session_stats<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
) -> Result<Json<SessionStatsResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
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
