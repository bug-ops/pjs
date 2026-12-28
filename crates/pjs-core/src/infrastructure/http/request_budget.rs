//! Bounds the bytes of the request bodies being received or not decoded yet.
//!
//! A body is charged as it arrives, not by its `Content-Length`, and holds its
//! share until its bytes are dropped: for a stream creation, after the document
//! is decoded.

use std::{
    convert::Infallible,
    mem,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, ready},
};

use axum::{
    BoxError, RequestExt,
    body::{Body, BodyDataStream, Bytes},
    extract::{FromRequest, Request},
    response::{IntoResponse, Response},
};
use futures::StreamExt;
use hyper::body::Frame;

use crate::{
    domain::{
        DomainError,
        ports::{EventPublisherGat, FrameStoreGat, StreamRepositoryGat},
    },
    infrastructure::http::{
        axum_adapter::{PjsAppState, PjsError},
        body_budget::{Charge, ClientBudget},
        extract::Client,
    },
};

/// Refusal of a request whose body the budget has no room for.
pub(crate) struct RequestBudgetExhausted;

impl IntoResponse for RequestBudgetExhausted {
    fn into_response(self) -> Response {
        let reason = "the request bodies being received are at their byte limit";
        let error = DomainError::ResourceExhausted(reason.to_string());
        PjsError::Application(error.into()).into_response()
    }
}

/// `E` extracted from a body charged to the request budget of the state.
///
/// The extracted bytes keep the charge, so `E` may hand them on undecoded.
pub(crate) struct Budgeted<E>(pub(crate) E);

impl<E, R, P, F> FromRequest<PjsAppState<R, P, F>> for Budgeted<E>
where
    E: FromRequest<PjsAppState<R, P, F>, Rejection = Infallible>,
    R: StreamRepositoryGat + Send + Sync + 'static,
    P: EventPublisherGat + Send + Sync + 'static,
    F: FrameStoreGat + Send + Sync + 'static,
{
    type Rejection = RequestBudgetExhausted;

    async fn from_request(
        request: Request,
        state: &PjsAppState<R, P, F>,
    ) -> Result<Self, Self::Rejection> {
        let refused = Arc::new(AtomicBool::new(false));
        let budget = state
            .request_budget
            .for_client(Client::of(request.extensions()));
        // Limited before it is buffered, not only by the extractor after.
        let request = charged(request.with_limited_body(), budget, Arc::clone(&refused));
        let Ok(extracted) = E::from_request(request, state).await;
        if refused.load(Ordering::Relaxed) {
            return Err(RequestBudgetExhausted);
        }
        Ok(Self(extracted))
    }
}

/// `request` with its body read into one chunk that holds a share of `budget`.
/// Sets `refused` when there is no room for it.
///
/// Reading is left to whoever polls the body, so a request rejected for its
/// headers is not read.
fn charged(request: Request, budget: ClientBudget, refused: Arc<AtomicBool>) -> Request {
    request.map(|body| {
        Body::new(ChargedBody {
            chunks: Some(body.into_data_stream()),
            held: HeldBody::default(),
            budget,
            refused,
        })
    })
}

/// A body that yields all of another at once, charged as it arrives.
///
/// Not [`Body::from_stream`], which wraps errors once more: the extractor would
/// no longer tell the body size limit apart.
struct ChargedBody {
    /// `None` once the body is handed on.
    chunks: Option<BodyDataStream>,
    held: HeldBody,
    budget: ClientBudget,
    refused: Arc<AtomicBool>,
}

impl hyper::body::Body for ChargedBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let this = self.get_mut();
        let Some(chunks) = &mut this.chunks else {
            return Poll::Ready(None);
        };
        while let Some(chunk) = ready!(chunks.poll_next_unpin(cx)) {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(error) => return Poll::Ready(Some(Err(error.into_inner()))),
            };
            if !this.held.push(&this.budget, &chunk) {
                this.refused.store(true, Ordering::Relaxed);
                this.chunks = None;
                return Poll::Ready(Some(Err("request budget exhausted".into())));
            }
        }
        this.chunks = None;
        let whole = Bytes::from_owner(mem::take(&mut this.held));
        Poll::Ready(Some(Ok(Frame::data(whole))))
    }
}

/// A body copied out of the transport buffers, with its share of the budget.
#[derive(Default)]
struct HeldBody {
    data: Vec<u8>,
    charge: Option<Charge>,
}

impl HeldBody {
    /// Appends `chunk`, or returns `false` when the budget has no room for it.
    fn push(&mut self, budget: &ClientBudget, chunk: &[u8]) -> bool {
        let needed = self.data.len() + chunk.len();
        if needed > self.data.capacity() {
            // Grown by hand: the capacity is what the body is charged.
            let capacity = needed.next_power_of_two();
            let held = self.data.capacity();
            let Some(more) = budget.try_take(held, capacity - held) else {
                return false;
            };
            match &mut self.charge {
                Some(charge) => charge.merge(more),
                None => self.charge = Some(more),
            }
            self.data.reserve_exact(capacity - self.data.len());
        }
        self.data.extend_from_slice(chunk);
        true
    }
}

impl AsRef<[u8]> for HeldBody {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}
