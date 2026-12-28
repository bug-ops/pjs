//! Runs CPU-bound document work off the async worker, with bounded parallelism.
//!
//! Shared by the HTTP delivery path and the WebSocket transport, so that a large
//! document never stalls the other tasks of a Tokio worker.

use crate::domain::{
    entities::{Frame, frame::FrameBody},
    value_objects::{JsonData, PathSegment},
};
#[cfg(feature = "http-server")]
use pjson_rs_domain::MAX_DESERIALIZE_BYTES;
use std::{
    num::{NonZeroU32, NonZeroUsize},
    sync::{Arc, LazyLock},
};
use tokio::{
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore},
};

/// Documents whose processing cost passes this many byte-equivalents are
/// processed on the blocking pool; see [`is_large`].
///
/// The cost counts every value, all text, and the path each planned patch
/// repeats. The costliest documents measured below it take under 0.2 ms to plan,
/// a fifth of the 1 ms inline budget.
pub(crate) const INLINE_DOCUMENT_MAX_COST: usize = 32 * 1024;

/// WebSocket text frames above this many bytes are decoded on the blocking
/// pool: a frame of small objects takes about 0.3 ms per KiB to decode.
#[cfg(feature = "websocket-server")]
pub(crate) const INLINE_FRAME_MAX_BYTES: usize = 2 * 1024;

/// Byte-equivalents one value adds on top of the text it holds.
const NODE_COST: usize = 32;

/// Byte-equivalents one step of a patch path adds on top of its key.
const PATH_STEP_COST: usize = 16;

#[cfg(feature = "http-server")]
/// Decoded memory all permits of one owner stand for.
///
/// It is not a ceiling on the heap: a growing container keeps its old
/// allocation, which is not counted, so documents decoded at once may briefly
/// use up to half as much again, besides their encoded text.
const MAX_DECODING_BYTES: usize = 4 * MAX_DESERIALIZE_BYTES;

#[cfg(feature = "http-server")]
/// Upper estimate of the memory a decoded document takes per byte of its text.
/// Nested arrays come closest: two bytes a level, each with room for four
/// values.
const MAX_DECODED_EXPANSION: usize = 128;

/// Permits of one owner: the CPU count, read once so that the semaphores and
/// the shares taken from them agree.
static PERMITS: LazyLock<usize> =
    LazyLock::new(|| std::thread::available_parallelism().map_or(1, NonZeroUsize::get));

/// Permits [`default_permits`] creates.
#[cfg(feature = "websocket-server")]
pub(crate) fn permit_count() -> usize {
    *PERMITS
}

/// Permits for one owner of document work: one job per CPU.
pub(crate) fn default_permits() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(*PERMITS))
}

#[cfg(feature = "http-server")]
/// Permits of [`default_permits`] to hold while a text of `encoded_len` bytes is
/// decoded and stored, or `None` for one short enough to decode inline.
///
/// All permits together stand for [`MAX_DECODING_BYTES`], and a document takes
/// the share its length may decode to.
pub(crate) fn decoding_permits(encoded_len: usize) -> Option<NonZeroU32> {
    (encoded_len > INLINE_DOCUMENT_MAX_COST)
        .then(|| decoding_share(encoded_len, *PERMITS, MAX_DESERIALIZE_BYTES))
}

/// Permits out of `permits` to hold while a WebSocket text frame of
/// `encoded_len` bytes is decoded and its document planned, or `None` for one
/// short enough to decode inline.
///
/// Nothing limits the memory of the decoded frame, so a large one may take all
/// of them.
#[cfg(feature = "websocket-server")]
pub(crate) fn frame_decoding_permits(encoded_len: usize, permits: usize) -> Option<NonZeroU32> {
    (encoded_len > INLINE_FRAME_MAX_BYTES)
        .then(|| decoding_share(encoded_len, permits, MAX_DECODING_BYTES))
}

#[cfg(feature = "http-server")]
/// The share of `permits` for a text of `encoded_len` bytes that decodes to at
/// most `limit` bytes: at least one, and `limit` out of [`MAX_DECODING_BYTES`]
/// rounded up at most.
fn decoding_share(encoded_len: usize, permits: usize, limit: usize) -> NonZeroU32 {
    let bytes = encoded_len.saturating_mul(MAX_DECODED_EXPANSION).min(limit);
    // In `u64`: the product overflows a 32-bit `usize`.
    let share = (permits as u64)
        .saturating_mul(bytes as u64)
        .div_ceil(MAX_DECODING_BYTES as u64);
    u32::try_from(share)
        .ok()
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::MIN)
}

/// Whether processing `data` costs more than [`INLINE_DOCUMENT_MAX_COST`].
///
/// A patch is planned for every value reached through objects only, anything
/// but a non-empty object, and carries its whole path; one long key above many
/// values is therefore paid once per value.
///
/// The walk stops at the limit, so it takes time and memory proportional to the
/// limit rather than to the document.
pub(crate) fn is_large(data: &JsonData) -> bool {
    exceeds_limit(data, Some(0), &mut 0)
}

/// Whether releasing all of `documents` costs more than
/// [`INLINE_DOCUMENT_MAX_COST`].
pub(crate) fn are_documents_large<'a>(documents: impl IntoIterator<Item = &'a JsonData>) -> bool {
    let mut cost = 0_usize;
    documents
        .into_iter()
        .any(|data| exceeds_limit(data, None, &mut cost))
}

/// Whether encoding or releasing `frames` costs more than
/// [`INLINE_DOCUMENT_MAX_COST`].
///
/// Text is counted by its length, so nothing is encoded or scanned, and the
/// walk stops at the limit.
pub(crate) fn are_frames_large<'a>(frames: impl IntoIterator<Item = &'a Frame>) -> bool {
    let mut cost = 0_usize;
    frames.into_iter().any(|frame| {
        let metadata = frame.metadata().iter();
        let text = metadata.map(|(key, value)| key.len() + value.len());
        if text_exceeds_limit(std::iter::once(NODE_COST).chain(text), &mut cost) {
            return true;
        }
        match frame.body() {
            FrameBody::Skeleton(data) => exceeds_limit(data, None, &mut cost),
            FrameBody::Patch(patches) => patches.iter().any(|patch| {
                let path = patch.path().segments().iter().map(|segment| match segment {
                    PathSegment::Key(key) => key.len() + PATH_STEP_COST,
                    PathSegment::Index(_) => PATH_STEP_COST,
                });
                text_exceeds_limit(path, &mut cost) || exceeds_limit(patch.value(), None, &mut cost)
            }),
            FrameBody::Complete { checksum } => {
                text_exceeds_limit(checksum.iter().map(String::len), &mut cost)
            }
            FrameBody::Error { message, code } => {
                let code = code.iter().map(String::len);
                text_exceeds_limit(code.chain([message.len()]), &mut cost)
            }
            // `FrameBody` is `#[non_exhaustive]`.
            _ => true,
        }
    })
}

/// Adds `lengths` to `cost`, stopping once it passes the limit.
fn text_exceeds_limit(lengths: impl IntoIterator<Item = usize>, cost: &mut usize) -> bool {
    lengths.into_iter().any(|length| {
        *cost = cost.saturating_add(length);
        *cost > INLINE_DOCUMENT_MAX_COST
    })
}

/// Adds the cost of `data` to `cost`, stopping once it passes the limit.
///
/// `path` is the cost of the path to `data`, or `None` where no patch is
/// planned below it, as inside an array, which is patched as a whole.
fn exceeds_limit(data: &JsonData, path: Option<usize>, cost: &mut usize) -> bool {
    let mut pending = vec![(data, path)];
    while let Some((node, path)) = pending.pop() {
        *cost = cost.saturating_add(NODE_COST);
        // Every pending value costs at least `NODE_COST`, so more than this
        // many could never be reached.
        let room = INLINE_DOCUMENT_MAX_COST.saturating_sub(*cost) / NODE_COST + 1;
        match node {
            JsonData::Object(map) if !map.is_empty() => {
                for (key, value) in map.iter().take(room) {
                    *cost = cost.saturating_add(key.len());
                    let below = path.map(|path| path.saturating_add(key.len() + PATH_STEP_COST));
                    pending.push((value, below));
                }
            }
            leaf => {
                *cost = cost.saturating_add(path.unwrap_or_default());
                match leaf {
                    JsonData::String(text) => *cost = cost.saturating_add(text.len()),
                    JsonData::Array(items) => {
                        pending.extend(items.iter().take(room).map(|item| (item, None)));
                    }
                    _ => {}
                }
            }
        }
        if *cost > INLINE_DOCUMENT_MAX_COST {
            return true;
        }
    }
    false
}

/// A permit from `permits` for work that is `expensive` and can leave the async
/// worker, which needs a Tokio runtime; `None` for work to run inline.
///
/// Waiting suspends only the caller, and dropping the future takes nothing.
pub(crate) async fn permit_for(
    permits: &Arc<Semaphore>,
    expensive: bool,
) -> Option<OwnedSemaphorePermit> {
    permits_for(permits, expensive.then_some(NonZeroU32::MIN)).await
}

/// Like [`permit_for`], for work that takes `count` permits at once; `None` is
/// work to run inline.
pub(crate) async fn permits_for(
    permits: &Arc<Semaphore>,
    count: Option<NonZeroU32>,
) -> Option<OwnedSemaphorePermit> {
    match count {
        Some(count) if Handle::try_current().is_ok() => {
            Some(acquire(Arc::clone(permits), count).await)
        }
        _ => None,
    }
}

/// Runs `work` on the blocking pool under `permit`, or inline without one, and
/// hands the permit back with the output.
///
/// Offloaded work holds its permit until it has finished even when this future
/// is dropped first: abandoned jobs keep counting against the limit while they
/// use the CPU. A panic in `work` is propagated to the caller. A cancelled
/// blocking task (only while the runtime shuts down) leaves this future pending
/// forever.
pub(crate) async fn run_permitted<T, F>(
    permit: Option<OwnedSemaphorePermit>,
    work: F,
) -> (T, Option<OwnedSemaphorePermit>)
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    match permit {
        Some(permit) => {
            let (output, permit) = spawn_held(permit, work).await;
            (output, Some(permit))
        }
        None => (work(), None),
    }
}

/// Runs `work` inline, unless it is `expensive` and a Tokio runtime is present.
///
/// See [`run_permitted`] for the behavior of offloaded work.
pub(crate) async fn run_bounded<T, F>(permits: &Arc<Semaphore>, expensive: bool, work: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let permit = permit_for(permits, expensive).await;
    run_permitted(permit, work).await.0
}

#[expect(clippy::expect_used, reason = "the semaphore is never closed")]
async fn acquire(permits: Arc<Semaphore>, count: NonZeroU32) -> OwnedSemaphorePermit {
    permits
        .acquire_many_owned(count.get())
        .await
        .expect("permits are never closed")
}

async fn spawn_held<T, F>(permit: OwnedSemaphorePermit, work: F) -> (T, OwnedSemaphorePermit)
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let span = tracing::Span::current();
    let joined = tokio::task::spawn_blocking(move || (span.in_scope(work), permit)).await;
    match joined {
        Ok(output) => output,
        Err(join_error) => match join_error.try_into_panic() {
            Ok(payload) => std::panic::resume_unwind(payload),
            Err(_) => std::future::pending().await,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::value_objects::StreamId;

    #[test]
    fn small_documents_stay_inline() {
        for data in [
            JsonData::Null,
            JsonData::array(vec![JsonData::integer(1); 100]),
            JsonData::String("x".repeat(1024)),
        ] {
            assert!(!is_large(&data));
        }
    }

    #[test]
    fn many_values_or_much_text_are_large() {
        let long_key = "k".repeat(INLINE_DOCUMENT_MAX_COST);
        for data in [
            JsonData::array(vec![JsonData::integer(1); 2_000]),
            JsonData::String("x".repeat(INLINE_DOCUMENT_MAX_COST)),
            JsonData::object([(long_key, JsonData::Null)].into()),
            JsonData::array(vec![JsonData::array(vec![JsonData::Null; 100]); 20]),
        ] {
            assert!(is_large(&data));
        }
    }

    #[test]
    fn a_long_key_is_paid_by_every_patch_below_it() {
        let leaves = |count: usize| {
            (0..count)
                .map(|i| (i.to_string(), JsonData::integer(1)))
                .collect()
        };
        let under = |key: String, value| JsonData::object([(key, value)].into());

        let repeated = under("k".repeat(4_000), JsonData::object(leaves(499)));
        let once = under(
            "k".repeat(4_000),
            JsonData::array(vec![JsonData::Null; 499]),
        );
        let deep = (0..40).fold(JsonData::object(leaves(100)), |data, _| {
            under("k".to_string(), data)
        });

        assert!(is_large(&repeated));
        assert!(!is_large(&once));
        assert!(is_large(&deep));
    }

    #[test]
    fn frames_are_large_by_their_total_cost() {
        let skeleton = |data| Frame::skeleton(StreamId::new(), 1, data);
        let text = |len| skeleton(JsonData::string("x".repeat(len)));
        let tagged = skeleton(JsonData::Null)
            .with_metadata("tag".to_owned(), "x".repeat(INLINE_DOCUMENT_MAX_COST));

        assert!(!are_frames_large(&[text(1_000), text(1_000)]));
        assert!(are_frames_large(&[text(INLINE_DOCUMENT_MAX_COST)]));
        assert!(are_frames_large(&vec![text(1_000); 40]));
        assert!(are_frames_large(&[tagged]));
        assert!(are_frames_large(&[Frame::error(
            StreamId::new(),
            1,
            "x".repeat(INLINE_DOCUMENT_MAX_COST),
            None,
        )]));
    }

    #[cfg(feature = "http-server")]
    #[test]
    fn a_large_text_takes_up_to_a_quarter_of_the_permits() {
        let large = 10 * 1024 * 1024;
        let share = |len, permits| decoding_share(len, permits, MAX_DESERIALIZE_BYTES).get();
        for (permits, quarter) in [(1, 1), (3, 1), (12, 3), (64, 16)] {
            assert_eq!(share(large, permits), quarter, "{permits}");
        }
        assert_eq!(share(usize::MAX, 64), 16);
    }

    #[cfg(feature = "websocket-server")]
    #[test]
    fn a_large_frame_may_take_every_permit() {
        assert_eq!(frame_decoding_permits(INLINE_FRAME_MAX_BYTES, 64), None);
        for (len, share) in [
            (INLINE_FRAME_MAX_BYTES + 1, 1),
            (1 << 20, 16),
            (usize::MAX, 64),
        ] {
            let permits = frame_decoding_permits(len, 64).unwrap();
            assert_eq!(permits.get(), share, "{len}");
        }
    }

    #[cfg(feature = "http-server")]
    #[test]
    fn a_short_text_takes_few_permits_or_none() {
        assert_eq!(decoding_permits(INLINE_DOCUMENT_MAX_COST), None);
        assert!(decoding_permits(INLINE_DOCUMENT_MAX_COST + 1).is_some());
        let least = decoding_share(INLINE_DOCUMENT_MAX_COST + 1, 64, MAX_DESERIALIZE_BYTES);
        assert_eq!(least.get(), 1);
    }

    #[tokio::test]
    async fn weighted_work_holds_its_share_of_permits() {
        let permits = Arc::new(Semaphore::new(4));

        let held = permits_for(&permits, NonZeroU32::new(3)).await;
        assert_eq!(permits.available_permits(), 1);
        drop(held);
        assert_eq!(permits.available_permits(), 4);
    }

    #[tokio::test]
    async fn expensive_work_leaves_the_current_thread() {
        let caller = std::thread::current().id();
        let permits = default_permits();

        let inline = run_bounded(&permits, false, || std::thread::current().id()).await;
        let offloaded = run_bounded(&permits, true, || std::thread::current().id()).await;

        assert_eq!(inline, caller);
        assert_ne!(offloaded, caller);
    }
}
