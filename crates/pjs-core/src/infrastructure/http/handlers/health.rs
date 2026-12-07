//! System-wide health and statistics endpoints.

use axum::{Json, extract::State};

use crate::{
    application::{
        handlers::{QueryHandlerGat, query_handlers::SystemQueryHandler},
        queries::{GetSystemStatsQuery, StatsScope, SystemStatsResponse},
    },
    domain::ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
    infrastructure::http::{
        axum_adapter::{PjsAppState, PjsError},
        extract::RequestPrincipal,
    },
};

/// System health endpoint
pub(crate) async fn system_health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "status": "healthy",
        "version": env!("CARGO_PKG_VERSION"),
        "features": ["pjs_streaming", "axum_integration", "gat_handlers"]
    }))
}

/// Statistics over the caller's sessions: counts and frame throughput.
pub(crate) async fn get_system_stats<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    RequestPrincipal(principal): RequestPrincipal,
) -> Result<Json<SystemStatsResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    query_system_stats(&state, StatsScope::OwnedBy(principal))
        .await
        .map(Json)
}

/// Runs the system-stats query shared by `GET /pjs/stats` and the `/metrics` gauges.
pub(crate) async fn query_system_stats<R, P, F>(
    state: &PjsAppState<R, P, F>,
    scope: StatsScope,
) -> Result<SystemStatsResponse, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let query = GetSystemStatsQuery { scope };

    let response = <SystemQueryHandler<R> as QueryHandlerGat<GetSystemStatsQuery>>::handle(
        &*state.system_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(response)
}
