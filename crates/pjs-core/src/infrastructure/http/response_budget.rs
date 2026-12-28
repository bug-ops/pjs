//! Encodes the large responses (frame pages, session queries and dictionaries)
//! under a [`BodyBudget`](super::body_budget::BodyBudget).
//!
//! A body is encoded into segments that hold their share of one byte budget
//! until the transport has written or copied them, so that clients which do not
//! read cannot make the server hold ever more encoded responses.

use std::{convert::Infallible, fmt::Display, io};

use axum::{
    body::{Body, Bytes},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use futures::stream;
use serde::Serialize;

use crate::{
    domain::DomainError,
    infrastructure::http::{
        axum_adapter::PjsError,
        body_budget::{Charge, ClientBudget},
    },
};

/// Why a response without room in its budget is refused.
pub(crate) const RESPONSE_REFUSED: &str = "the responses being sent are at their byte limit";

/// Largest segment; the budget is taken one segment at a time.
const SEGMENT_BYTES: usize = 64 * 1024;

impl ClientBudget {
    /// A writer whose body takes its bytes from this budget.
    pub(crate) fn writer(&self) -> SegmentWriter {
        SegmentWriter {
            budget: self.clone(),
            current: Vec::new(),
            charged: 0,
            body: EncodedBody::default(),
            exhausted: false,
        }
    }

    /// The body that `write` produces, charged to this budget.
    pub(crate) fn encode<E: Display>(
        &self,
        write: impl FnOnce(&mut SegmentWriter) -> Result<(), E>,
    ) -> Result<EncodedBody, PjsError> {
        let mut writer = self.writer();
        let written = write(&mut writer);
        writer
            .finish(written)
            .map_err(|error| error.into_pjs_error(RESPONSE_REFUSED))
    }

    /// `value` as a JSON response charged to this budget.
    pub(crate) fn json_response(&self, value: &impl Serialize) -> Result<Response, PjsError> {
        let body = self.encode(|writer| serde_json::to_writer(writer, value))?;
        Ok(body.into_json_response())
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
        self.into_response_of("application/json")
    }

    /// A response of this body as `content_type`, with its `Content-Length`.
    pub(crate) fn into_response_of(self, content_type: &'static str) -> Response {
        let headers = [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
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
    _charge: Charge,
}

impl AsRef<[u8]> for Segment {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

/// Encodes a body into budgeted segments.
pub(crate) struct SegmentWriter {
    budget: ClientBudget,
    current: Vec<u8>,
    /// Bytes taken for the sealed segments.
    charged: usize,
    body: EncodedBody,
    exhausted: bool,
}

impl SegmentWriter {
    fn seal(&mut self) -> io::Result<()> {
        if self.current.is_empty() {
            return Ok(());
        }
        let capacity = self.current.capacity();
        let Some(charge) = self.budget.try_take(self.charged, capacity) else {
            self.exhausted = true;
            return Err(io::Error::other("response budget exhausted"));
        };
        self.charged += capacity;
        let data = std::mem::take(&mut self.current);
        self.body.len += data.len();
        self.body.segments.push(Bytes::from_owner(Segment {
            data,
            _charge: charge,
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
    use crate::infrastructure::http::{body_budget::BodyBudget, extract::Client};
    use std::{io::Write, num::NonZeroUsize};

    fn budget(bytes: usize) -> BodyBudget {
        BodyBudget::new(NonZeroUsize::new(bytes).expect("positive"))
    }

    fn encode(budget: &BodyBudget, data: &[u8]) -> Result<EncodedBody, EncodeError<io::Error>> {
        let mut writer = budget.for_client(Client(None)).writer();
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
