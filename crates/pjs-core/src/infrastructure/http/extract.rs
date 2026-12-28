//! Request extractors that tie a route to the caller's identity.
//!
//! Every `{session_id}` route obtains its [`SessionId`] from
//! [`AuthorizedSession`], so no handler can act on a session before ownership is
//! checked.

use std::net::{IpAddr, SocketAddr};

use axum::{
    extract::{ConnectInfo, FromRequestParts, RawPathParams},
    http::{Extensions, request::Parts},
};

use crate::{
    application::{
        handlers::{QueryHandlerGat, query_handlers::SessionQueryHandler},
        queries::AuthorizeSessionAccessQuery,
    },
    domain::{
        ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
        principal::Principal,
        value_objects::SessionId,
    },
    infrastructure::http::{
        axum_adapter::{PjsAppState, PjsError, parse_session_id},
        serve::accept_rate_limit_key,
    },
};

/// The caller identified by the auth layer, [`Principal::Anonymous`] without one.
pub(crate) struct RequestPrincipal(pub(crate) Principal);

impl<S: Send + Sync> FromRequestParts<S> for RequestPrincipal {
    type Rejection = !;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<Principal>()
                .cloned()
                .unwrap_or_default(),
        ))
    }
}

/// The address that the bytes of a request are counted against, `None` when the
/// server does not report one.
///
/// Forwarded headers are not read. Addresses are grouped as
/// [`serve_with_limits`](super::serve::serve_with_limits) groups them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Client(pub(crate) Option<IpAddr>);

impl Client {
    pub(crate) fn of(extensions: &Extensions) -> Self {
        Self(
            extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(peer)| accept_rate_limit_key(peer.ip())),
        )
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = !;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of(&parts.extensions))
    }
}

/// The `{session_id}` path segment of a session the caller owns.
///
/// A foreign session is rejected exactly like an unknown one.
pub(crate) struct AuthorizedSession(pub(crate) SessionId);

impl<R, P, F> FromRequestParts<PjsAppState<R, P, F>> for AuthorizedSession
where
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    type Rejection = PjsError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &PjsAppState<R, P, F>,
    ) -> Result<Self, Self::Rejection> {
        let raw = RawPathParams::from_request_parts(parts, state)
            .await
            .ok()
            .and_then(|params| {
                params
                    .iter()
                    .find(|(name, _)| *name == "session_id")
                    .map(|(_, value)| value.to_owned())
            })
            .ok_or_else(|| PjsError::HttpError("route has no session id".into()))?;
        let session_id = parse_session_id(raw)?;
        let RequestPrincipal(principal) = RequestPrincipal::from_request_parts(parts, state)
            .await
            .unwrap_or_else(|never| never);

        <SessionQueryHandler<R> as QueryHandlerGat<AuthorizeSessionAccessQuery>>::handle(
            &*state.session_query_handler,
            AuthorizeSessionAccessQuery {
                session_id: session_id.into(),
                principal,
            },
        )
        .await?;
        Ok(Self(session_id))
    }
}
