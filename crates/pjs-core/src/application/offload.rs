//! Runs CPU-bound document work off the async worker, with bounded parallelism.
//!
//! Shared by the HTTP delivery path and the WebSocket transport, so that a large
//! document never stalls the other tasks of a Tokio worker.

use crate::domain::value_objects::JsonData;
use std::{num::NonZeroUsize, sync::Arc};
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

/// Byte-equivalents one value adds on top of the text it holds.
const NODE_COST: usize = 32;

/// Byte-equivalents one step of a patch path adds on top of its key.
const PATH_STEP_COST: usize = 16;

/// Permits for one owner of document work: one job per CPU.
pub(crate) fn default_permits() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(
        std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
    ))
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
    let mut cost = 0_usize;
    // The cost of the path to a value, or `None` inside an array, which is
    // patched as a whole.
    let mut pending = vec![(data, Some(0_usize))];
    while let Some((node, path)) = pending.pop() {
        cost = cost.saturating_add(NODE_COST);
        // Every pending value costs at least `NODE_COST`, so more than this
        // many could never be reached.
        let room = INLINE_DOCUMENT_MAX_COST.saturating_sub(cost) / NODE_COST + 1;
        match node {
            JsonData::Object(map) if !map.is_empty() => {
                for (key, value) in map.iter().take(room) {
                    cost = cost.saturating_add(key.len());
                    let below = path.map(|path| path.saturating_add(key.len() + PATH_STEP_COST));
                    pending.push((value, below));
                }
            }
            leaf => {
                cost = cost.saturating_add(path.unwrap_or_default());
                match leaf {
                    JsonData::String(text) => cost = cost.saturating_add(text.len()),
                    JsonData::Array(items) => {
                        pending.extend(items.iter().take(room).map(|item| (item, None)));
                    }
                    _ => {}
                }
            }
        }
        if cost > INLINE_DOCUMENT_MAX_COST {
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
    if expensive && Handle::try_current().is_ok() {
        Some(acquire(Arc::clone(permits)).await)
    } else {
        None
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
async fn acquire(permits: Arc<Semaphore>) -> OwnedSemaphorePermit {
    permits
        .acquire_owned()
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
