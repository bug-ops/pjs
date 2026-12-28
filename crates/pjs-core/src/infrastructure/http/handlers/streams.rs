//! Stream lifecycle handlers: create, start, generate frames, cancel, fetch, list frames.

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{FromRequest, Path as AxumPath, Query, Request, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::de::IgnoredAny;
use sonic_rs::writer::BufferedWriter;

use std::{fmt::Display, num::NonZeroUsize};

use crate::{
    application::ApplicationError,
    application::{
        commands::{
            CancelStreamCommand, CreateStreamCommand, GenerateFramesCommand, StartStreamCommand,
        },
        dto::PriorityDto,
        handlers::{CommandHandlerGat, QueryHandlerGat, query_handlers::StreamQueryHandler},
        queries::{FramesResponse, GetStreamFramesQuery, GetStreamQuery, StreamResponse},
    },
    domain::{
        DomainError,
        entities::Frame,
        ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
        value_objects::{Priority, StreamId},
    },
    infrastructure::http::{
        axum_adapter::{
            FrameQueryParams, GenerateFramesRequest, GenerateFramesResponse, PjsAppState, PjsError,
            StartStreamRequest, parse_stream_id,
        },
        extract::AuthorizedSession,
        headers,
        request_budget::Budgeted,
        response_budget::{EncodeError, EncodedBody, SegmentWriter},
        streaming::{StreamFormat, frame_page_response, write_frames},
    },
};

const RESPONSE_REFUSED: &str = "the responses being sent are at their byte limit";

/// The delivery of generated frames is committed before they are encoded.
const GENERATED_FRAMES_REFUSED: &str = "the responses being sent are at their byte limit; \
     the frames are generated, read them with GET .../frames";

/// Encodes a body of `frames` under the response budget of the state, or fails
/// with `refused` when it has no room.
async fn encode_body<R, P, F, E>(
    state: &PjsAppState<R, P, F>,
    frames: Vec<Frame>,
    refused: &'static str,
    write: impl FnOnce(Vec<Frame>, &mut SegmentWriter) -> Result<(), E> + Send + 'static,
) -> Result<EncodedBody, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
    E: Display + Send + 'static,
{
    let budget = state.response_budget.clone();
    state
        .command_handler
        .encode_frames(frames, move |frames| {
            let mut writer = budget.writer();
            let written = write(frames, &mut writer);
            writer.finish(written)
        })
        .await
        .map_err(|error| match error {
            EncodeError::Exhausted => {
                let error = DomainError::ResourceExhausted(refused.to_string());
                PjsError::Application(error.into())
            }
            EncodeError::Serialization(error) => {
                tracing::error!(%error, "failed to encode the frames");
                PjsError::HttpError("failed to encode the response".into())
            }
        })
}

/// A body the [`Json`] extractor would accept, not decoded yet.
pub(crate) struct EncodedJson(Bytes);

impl<S: Send + Sync> FromRequest<S> for EncodedJson {
    type Rejection = JsonRejection;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        // The media type check of `Json`, run against a stand-in body.
        let mut probe = Request::new(Body::from("null"));
        *probe.headers_mut() = request.headers().clone();
        let Json(_) = Json::<IgnoredAny>::from_request(probe, state).await?;
        Ok(Self(Bytes::from_request(request, state).await?))
    }
}

/// Create a new stream within a session
pub(crate) async fn create_stream<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    Budgeted(request): Budgeted<Result<EncodedJson, JsonRejection>>,
) -> Result<Json<serde_json::Value>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let EncodedJson(body) = request?;

    // Decoded by the command handler, which bounds how many documents exist.
    let stream_id: StreamId = state
        .command_handler
        .create_stream_encoded(body.len(), move || {
            Json::<StartStreamRequest>::from_bytes(&body).map(|Json(request)| CreateStreamCommand {
                session_id: session_id.into(),
                source_data: request.data,
                config: None,
            })
        })
        .await
        .map_err(PjsError::Application)??;

    Ok(Json(serde_json::json!({
        "stream_id": stream_id.to_string(),
        "status": "created"
    })))
}

/// Start streaming for a specific stream
pub(crate) async fn start_stream<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
) -> Result<Json<serde_json::Value>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let command = StartStreamCommand {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
    };

    CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    Ok(Json(serde_json::json!({
        "stream_id": stream_id.to_string(),
        "status": "started"
    })))
}

/// Generate priority-filtered frames for an existing stream.
///
/// Dispatches [`GenerateFramesCommand`] so the produced frames are fed into
/// the per-session dictionary-training corpus (see
/// [`PjsAppState::with_dictionary_store`]). Without this route the
/// `GET /pjs/sessions/{id}/dictionary` endpoint stays at `404 Not Found` for
/// HTTP-only clients regardless of how many sessions and streams they create.
pub(crate) async fn generate_frames<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
    Budgeted(request): Budgeted<Result<Option<Json<GenerateFramesRequest>>, JsonRejection>>,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let Json(request) = request?.unwrap_or_default();

    let priority_value = request
        .priority_threshold
        .unwrap_or(Priority::BACKGROUND.value());
    let priority_threshold =
        PriorityDto::new(priority_value).map_err(|e| PjsError::InvalidPriority(e.to_string()))?;
    let max_frames = NonZeroUsize::new(request.max_frames.unwrap_or(16)).ok_or_else(|| {
        PjsError::Application(ApplicationError::Validation(
            "max_frames must be greater than 0".to_string(),
        ))
    })?;

    let command = GenerateFramesCommand {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
        priority_threshold,
        max_frames,
    };

    let frames: Vec<Frame> = CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    let body = encode_body(
        &state,
        frames,
        GENERATED_FRAMES_REFUSED,
        |frames, writer| {
            let frame_count = frames.len();
            let response = GenerateFramesResponse {
                frames,
                frame_count,
            };
            serde_json::to_writer(writer, &response)
        },
    )
    .await?;
    Ok(body.into_json_response())
}

/// Cancel an active stream, releasing its slot in the session.
pub(crate) async fn cancel_stream<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
) -> Result<StatusCode, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let command = CancelStreamCommand {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
    };

    CommandHandlerGat::handle(&*state.command_handler, command)
        .await
        .map_err(PjsError::Application)?;

    Ok(StatusCode::NO_CONTENT)
}

/// Get stream information
pub(crate) async fn get_stream<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
) -> Result<Json<StreamResponse>, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let query = GetStreamQuery {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
    };

    let response = <StreamQueryHandler<R, F> as QueryHandlerGat<GetStreamQuery>>::handle(
        &*state.stream_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    Ok(Json(response))
}

/// Returns a filtered page of the frames kept in the frame store for a stream.
pub(crate) async fn get_stream_frames<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
    Query(params): Query<FrameQueryParams>,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let priority_filter = params
        .priority
        .map(|p| Priority::new(p).map(Into::into))
        .transpose()
        .map_err(|e: crate::domain::DomainError| PjsError::InvalidPriority(e.to_string()))?;

    let query = GetStreamFramesQuery {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
        since_sequence: params.since_sequence,
        priority_filter,
        limit: params.limit,
    };

    let FramesResponse {
        frames,
        total_count,
    } = <StreamQueryHandler<R, F> as QueryHandlerGat<GetStreamFramesQuery>>::handle(
        &*state.stream_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    let body = encode_body(&state, frames, RESPONSE_REFUSED, move |frames, writer| {
        let response = FramesResponse {
            frames,
            total_count,
        };
        serde_json::to_writer(writer, &response)
    })
    .await?;
    Ok(body.into_json_response())
}

/// Stream frames for a stream as an incremental, frame-delimited HTTP response.
///
/// This is a transport-level alternative to [`get_stream_frames`]: same query
/// parameters, same page (capped at `MAX_FRAMES_PAGE_SIZE` by the query handler),
/// same session/stream existence and priority-validation errors — but the page is
/// serialized and sent one frame at a time instead of buffered into a single JSON
/// envelope.
///
/// # Content negotiation
///
/// Selected from the `Accept` header only (see [`StreamFormat::from_accept_header`]);
/// there is no query-parameter override and an unnegotiable `Accept` never yields
/// `406`.
///
/// | `Accept` prefers | Format used | Response `Content-Type` |
/// |---|---|---|
/// | `text/event-stream` | Server-Sent Events | `text/event-stream` |
/// | `application/x-ndjson` | Newline-delimited JSON | `application/x-ndjson` |
/// | anything else — absent, `*/*`, `application/json`, `application/octet-stream`, unknown | JSON (NDJSON-of-objects) | `application/x-ndjson` |
///
/// `application/octet-stream` does not select a binary wire format: this route has
/// no real binary representation, so it falls back to NDJSON like every other
/// unmatched `Accept`.
///
/// # Not a live tail
///
/// This endpoint streams **one already-materialized page**, not a persistent
/// subscription — a live tail would need a frame-source port, which does not exist
/// today. Its value over [`get_stream_frames`] is content
/// negotiation, chunked incremental delivery instead of one contiguous buffer, and
/// exercising this crate's streaming serialization path on live traffic.
///
/// Because the stream is finite and emits no `id:`/`retry:` sentinel, a browser
/// `EventSource` will treat clean end-of-stream as a dropped connection and redial
/// on its default ~3s interval — callers using `EventSource` against this route
/// **must** call `.close()` after the final event. Clients that want continuous,
/// live push should use the WebSocket endpoint (`/ws`, served by the nestable
/// `create_websocket_router()`) instead. That route takes no session path
/// parameter: the session is established by the `StreamInit` message sent after
/// the upgrade. `retry:`/`Last-Event-ID` handling is out of scope for this route.
///
/// The whole page is encoded before the response starts, under the same permits
/// and response budget as [`get_stream_frames`]: a slow reader holds encoded
/// bytes, never the frames, and a page without room in the budget is answered
/// with `503`.
///
/// The response carries `X-Total-Count`, mirroring [`FramesResponse::total_count`],
/// since a frame-delimited stream has no envelope to carry it in-body.
pub(crate) async fn stream_stream_frames<R, P, F>(
    State(state): State<PjsAppState<R, P, F>>,
    AuthorizedSession(session_id): AuthorizedSession,
    AxumPath((_, stream_id)): AxumPath<(String, String)>,
    Query(params): Query<FrameQueryParams>,
    headers: HeaderMap,
) -> Result<Response, PjsError>
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    let stream_id = parse_stream_id(stream_id)?;

    let priority_filter = params
        .priority
        .map(|p| Priority::new(p).map(Into::into))
        .transpose()
        .map_err(|e: crate::domain::DomainError| PjsError::InvalidPriority(e.to_string()))?;

    let query = GetStreamFramesQuery {
        session_id: session_id.into(),
        stream_id: stream_id.into(),
        since_sequence: params.since_sequence,
        priority_filter,
        limit: params.limit,
    };

    let response = <StreamQueryHandler<R, F> as QueryHandlerGat<GetStreamFramesQuery>>::handle(
        &*state.stream_query_handler,
        query,
    )
    .await
    .map_err(PjsError::Application)?;

    let total_count = response.total_count;

    // This route offers no binary wire format (no real binary encoding exists —
    // see StreamFormat::Binary's docs); normalize it to the same NDJSON fallback
    // as every other unmatched Accept.
    let format = match StreamFormat::from_accept_header(&headers) {
        StreamFormat::Binary => StreamFormat::Json,
        other => other,
    };

    let page = encode_body(
        &state,
        response.frames,
        RESPONSE_REFUSED,
        move |frames, writer| write_frames(&frames, format, &mut BufferedWriter::new(writer)),
    )
    .await?;
    let mut http_response = frame_page_response(page, format).map_err(|e| {
        tracing::error!(error = %e, "failed to build streaming response");
        PjsError::HttpError("failed to build streaming response".into())
    })?;

    http_response.headers_mut().insert(
        headers::TOTAL_COUNT,
        axum::http::HeaderValue::from(total_count),
    );

    Ok(http_response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::offload,
        domain::value_objects::JsonData,
        infrastructure::{
            adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
            http::axum_adapter::create_pjs_router,
        },
    };
    use axum::{Router, body::to_bytes, http::header};
    use serde_json::{Value, json};
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };
    use tower::ServiceExt;

    const TEXT_LEN: usize = 64 * 1024;

    async fn send(router: &Router, method: &str, uri: &str, body: Value) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .expect("request builds");
        let response = router.clone().oneshot(request).await.expect("responds");
        assert_eq!(response.status(), StatusCode::OK, "{method} {uri}");
        response
    }

    async fn post(router: &Router, uri: &str, body: Value) -> Value {
        let response = send(router, "POST", uri, body).await;
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body reads");
        serde_json::from_slice(&bytes).expect("JSON body")
    }

    /// Takes every document permit of the handler until the senders drop.
    async fn take_document_permits(
        state: &PjsAppState<GatInMemoryStreamRepository, InMemoryEventPublisher>,
    ) -> Vec<mpsc::Sender<()>> {
        let (started, mut running) = tokio::sync::mpsc::unbounded_channel();
        let releases: Vec<_> = (0..offload::default_permits().available_permits())
            .map(|_| {
                let (release, held) = mpsc::channel::<()>();
                let (handler, started) = (Arc::clone(&state.command_handler), started.clone());
                tokio::spawn(async move {
                    let data = JsonData::string("x".repeat(TEXT_LEN));
                    let large = vec![Frame::skeleton(StreamId::new(), 1, data)];
                    handler
                        .encode_frames(large, move |_| {
                            started.send(()).expect("the test listens");
                            assert!(held.recv().is_err(), "released by dropping the sender");
                        })
                        .await;
                });
                release
            })
            .collect();
        for _ in &releases {
            running.recv().await.expect("a permit is taken");
        }
        releases
    }

    /// The route encodes under the permits of the command handler, not under
    /// those of [`BatchFrameStream::into_stream`] (#1055).
    #[tokio::test]
    async fn frames_stream_waits_for_the_permits_of_the_command_handler() {
        let state = PjsAppState::new(
            Arc::new(GatInMemoryStreamRepository::new()),
            Arc::new(InMemoryEventPublisher::new()),
        );
        let router = create_pjs_router().with_state(state.clone());

        let session = post(&router, "/pjs/sessions", json!({})).await;
        let streams = format!(
            "/pjs/sessions/{}/streams",
            session["session_id"].as_str().expect("session_id")
        );
        let data = json!({ "data": { "text": "x".repeat(TEXT_LEN) } });
        let stream = post(&router, &streams, data).await;
        let uri = format!(
            "{streams}/{}",
            stream["stream_id"].as_str().expect("stream_id")
        );
        post(&router, &format!("{uri}/start"), json!({})).await;
        post(&router, &format!("{uri}/generate-frames"), json!({})).await;

        let releases = take_document_permits(&state).await;

        let page = format!("{uri}/frames/stream");
        let mut response = std::pin::pin!(send(&router, "GET", &page, Value::Null));
        let waiting = tokio::time::timeout(Duration::from_millis(500), &mut response).await;
        assert!(waiting.is_err(), "the large frame must wait for a permit");

        drop(releases);
        let body = to_bytes(response.await.into_body(), usize::MAX).await;
        assert!(body.expect("body reads").len() > TEXT_LEN);
    }

    /// A body read but not decoded yet still counts against the request budget.
    #[tokio::test]
    async fn a_body_waiting_for_a_permit_keeps_its_share_of_the_request_budget() {
        let state = PjsAppState::new(
            Arc::new(GatInMemoryStreamRepository::new()),
            Arc::new(InMemoryEventPublisher::new()),
        );
        let budget = state.request_budget.clone();
        let whole = budget.available();
        let router = create_pjs_router().with_state(state.clone());
        let session = post(&router, "/pjs/sessions", json!({})).await;
        let streams = format!(
            "/pjs/sessions/{}/streams",
            session["session_id"].as_str().expect("session_id")
        );
        let releases = take_document_permits(&state).await;

        let data = json!({ "data": { "text": "x".repeat(TEXT_LEN) } });
        let mut created = std::pin::pin!(post(&router, &streams, data));
        let waiting = tokio::time::timeout(Duration::from_millis(500), &mut created).await;
        assert!(waiting.is_err(), "the large body must wait for a permit");
        assert!(whole - budget.available() > TEXT_LEN);

        drop(releases);
        created.await;
        assert_eq!(budget.available(), whole);
    }
}
