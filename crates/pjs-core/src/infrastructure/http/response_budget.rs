//! Bounds the bytes that bodies hold, and encodes the large responses (frame
//! pages and session queries) under such a budget.
//!
//! A body is encoded into segments that hold their share of one byte budget
//! until the transport has written or copied them, so that clients which do not
//! read cannot make the server hold ever more encoded responses.

use std::{convert::Infallible, fmt::Display, io, num::NonZeroUsize, sync::Arc};

use axum::{
    body::{Body, Bytes},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use futures::stream;
use serde::Serialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{domain::DomainError, infrastructure::http::axum_adapter::PjsError};

/// Why a response without room in its budget is refused.
pub(crate) const RESPONSE_REFUSED: &str = "the responses being sent are at their byte limit";

/// Largest segment; the budget is taken one segment at a time.
const SEGMENT_BYTES: usize = 64 * 1024;

/// A limit on the bytes that bodies hold at once. Clones share it.
#[derive(Debug, Clone)]
pub(crate) struct BodyBudget(Arc<Semaphore>);

impl BodyBudget {
    pub(crate) fn new(max_bytes: NonZeroUsize) -> Self {
        let permits = max_bytes.get().min(Semaphore::MAX_PERMITS);
        Self(Arc::new(Semaphore::new(permits)))
    }

    /// A share of `bytes`, returned when dropped, or `None` without room for
    /// it: the budget is never waited for.
    pub(crate) fn try_take(&self, bytes: usize) -> Option<OwnedSemaphorePermit> {
        let bytes = u32::try_from(bytes).ok()?;
        Arc::clone(&self.0).try_acquire_many_owned(bytes).ok()
    }

    /// A writer whose body takes its bytes from this budget.
    pub(crate) fn writer(&self) -> SegmentWriter {
        SegmentWriter {
            budget: self.clone(),
            current: Vec::new(),
            body: EncodedBody::default(),
            exhausted: false,
        }
    }

    /// `value` as a JSON response charged to this budget.
    pub(crate) fn json_response(&self, value: &impl Serialize) -> Result<Response, PjsError> {
        let mut writer = self.writer();
        let written = serde_json::to_writer(&mut writer, value);
        let body = writer
            .finish(written)
            .map_err(|error| error.into_pjs_error(RESPONSE_REFUSED))?;
        Ok(body.into_json_response())
    }

    #[cfg(test)]
    pub(crate) fn available(&self) -> usize {
        self.0.available_permits()
    }
}

/// An encoded body that holds its share of the budget.
#[derive(Debug, Default)]
pub(crate) struct EncodedBody {
    segments: Vec<Bytes>,
    len: usize,
}

impl EncodedBody {
    /// Each segment returns its share of the budget when its last handle drops.
    pub(crate) fn into_segments(self) -> Vec<Bytes> {
        self.segments
    }

    /// A JSON response of this body, with its `Content-Length`.
    pub(crate) fn into_json_response(self) -> Response {
        let headers = [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            ),
            (header::CONTENT_LENGTH, HeaderValue::from(self.len)),
        ];
        let segments = self.segments.into_iter().map(Ok::<_, Infallible>);
        (headers, Body::from_stream(stream::iter(segments))).into_response()
    }
}

/// Why a body could not be encoded.
#[derive(Debug)]
pub(crate) enum EncodeError<E> {
    /// The budget has no room for the body; it is never waited for.
    Exhausted,
    Serialization(E),
}

impl<E: Display> EncodeError<E> {
    /// The response to a body that could not be encoded, `refused` saying why
    /// there is no room for it.
    pub(crate) fn into_pjs_error(self, refused: &str) -> PjsError {
        match self {
            Self::Exhausted => {
                let error = DomainError::ResourceExhausted(refused.to_string());
                PjsError::Application(error.into())
            }
            Self::Serialization(error) => {
                tracing::error!(%error, "failed to encode the response");
                PjsError::HttpError("failed to encode the response".into())
            }
        }
    }
}

struct Segment {
    data: Vec<u8>,
    _permit: OwnedSemaphorePermit,
}

impl AsRef<[u8]> for Segment {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

/// Encodes a body into budgeted segments.
pub(crate) struct SegmentWriter {
    budget: BodyBudget,
    current: Vec<u8>,
    body: EncodedBody,
    exhausted: bool,
}

impl SegmentWriter {
    fn seal(&mut self) -> io::Result<()> {
        if self.current.is_empty() {
            return Ok(());
        }
        let Some(permit) = self.budget.try_take(self.current.capacity()) else {
            self.exhausted = true;
            return Err(io::Error::other("response budget exhausted"));
        };
        let data = std::mem::take(&mut self.current);
        self.body.len += data.len();
        self.body.segments.push(Bytes::from_owner(Segment {
            data,
            _permit: permit,
        }));
        Ok(())
    }

    /// The body, given the result of the serialization into this writer.
    pub(crate) fn finish<E>(
        mut self,
        written: Result<(), E>,
    ) -> Result<EncodedBody, EncodeError<E>> {
        // The serializer reports an exhausted budget as an error of its own.
        if self.exhausted {
            return Err(EncodeError::Exhausted);
        }
        written.map_err(EncodeError::Serialization)?;
        self.seal().map_err(|_| EncodeError::Exhausted)?;
        Ok(self.body)
    }
}

impl io::Write for SegmentWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.current.len() == SEGMENT_BYTES {
            self.seal()?;
        }
        let taken = buf.len().min(SEGMENT_BYTES - self.current.len());
        let needed = self.current.len() + taken;
        if needed > self.current.capacity() {
            // Grown by hand: the capacity is what a segment is charged.
            let capacity = needed.next_power_of_two().min(SEGMENT_BYTES);
            self.current.reserve_exact(capacity - self.current.len());
        }
        self.current.extend_from_slice(&buf[..taken]);
        Ok(taken)
    }

    /// Ends the segment, so that what follows is a body chunk of its own.
    fn flush(&mut self) -> io::Result<()> {
        self.seal()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn budget(bytes: usize) -> BodyBudget {
        BodyBudget::new(NonZeroUsize::new(bytes).expect("positive"))
    }

    fn encode(budget: &BodyBudget, data: &[u8]) -> Result<EncodedBody, EncodeError<io::Error>> {
        let mut writer = budget.writer();
        let written = writer.write_all(data);
        writer.finish(written)
    }

    #[test]
    fn a_body_keeps_its_bytes_and_holds_them_until_dropped() {
        let budget = budget(4 * SEGMENT_BYTES);
        let data: Vec<u8> = (0..2 * SEGMENT_BYTES + 100).map(|i| i as u8).collect();

        let body = encode(&budget, &data).expect("fits");

        assert_eq!(body.len, data.len());
        let segments = body.into_segments();
        assert_eq!(segments.len(), 3);
        assert_eq!(segments.concat(), data);
        assert!(budget.available() <= 2 * SEGMENT_BYTES - 100);
        drop(segments);
        assert_eq!(budget.available(), 4 * SEGMENT_BYTES);
    }

    #[test]
    fn a_small_body_is_not_charged_a_whole_segment() {
        let budget = budget(SEGMENT_BYTES);

        let _body = encode(&budget, &[0; 100]).expect("fits");

        assert_eq!(budget.available(), SEGMENT_BYTES - 128);
    }

    #[test]
    fn a_body_over_the_budget_is_refused_and_returns_what_it_took() {
        let budget = budget(2 * SEGMENT_BYTES);

        let refused = encode(&budget, &vec![0; 3 * SEGMENT_BYTES]);

        assert!(matches!(refused, Err(EncodeError::Exhausted)));
        assert_eq!(budget.available(), 2 * SEGMENT_BYTES);
    }
}
