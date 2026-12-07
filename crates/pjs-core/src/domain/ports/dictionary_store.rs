//! Port: resolve trained zstd dictionaries by session id.
//!
//! Intentionally **not** declared with `gat_port!` — the statically dispatched
//! `impl Future` ports are reserved for hot-path ports where allocation cost
//! matters. This port is invoked at most once per HTTP dictionary request and
//! once per sample submission, and it must stay object-safe (`dyn
//! DictionaryStore`), which return-position `impl Trait` does not allow. A boxed
//! future keeps it object-safe without pulling in `async-trait`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use pjson_rs_domain::value_objects::{SessionId, TrainedDictionary};

use crate::domain::DomainResult;

/// Heap-allocated future returned by [`DictionaryStore`] methods.
///
/// Using `Pin<Box<dyn Future + Send + '_>>` instead of `async_trait` keeps the
/// dependency tree clean. The lifetime `'a` ties the future to the store borrow.
pub type DictionaryFuture<'a, T> = Pin<Box<dyn Future<Output = DomainResult<T>> + Send + 'a>>;

/// Port for resolving and accumulating per-session trained dictionaries.
///
/// Implementations must be `Send + Sync` so they can be shared behind
/// `Arc<dyn DictionaryStore>` across Tokio tasks. The trait is identical in
/// every feature configuration; codec-specific training lives in adapters.
///
/// # Contract
///
/// - `get_dictionary` returns `Ok(None)` until training completes.
/// - `train_if_ready` accumulates samples and fires training exactly once when
///   the configured threshold is reached. Subsequent calls are no-ops.
/// - `wants_samples` is cheap, non-blocking and never creates or refreshes
///   per-session state. It may return `true` spuriously, but never `false`
///   while the store would still train on a sample.
/// - `evict_session` releases everything held for a session.
pub trait DictionaryStore: Send + Sync {
    /// Returns the trained dictionary for `session_id`.
    ///
    /// Returns `Ok(None)` when training has not yet completed (fewer than the
    /// configured number of samples or the session is unknown).
    ///
    /// # Examples
    ///
    /// ```rust
    /// use pjson_rs::domain::ports::dictionary_store::{DictionaryStore, NoopDictionaryStore};
    /// use pjson_rs_domain::value_objects::SessionId;
    ///
    /// # tokio_test::block_on(async {
    /// let store = NoopDictionaryStore;
    /// let result = store.get_dictionary(SessionId::new()).await.unwrap();
    /// assert!(result.is_none(), "Noop store always returns None");
    /// # });
    /// ```
    fn get_dictionary<'a>(
        &'a self,
        session_id: SessionId,
    ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>>;

    /// Append `sample` to the training corpus for `session_id`.
    ///
    /// When the corpus reaches the configured threshold, training fires exactly
    /// once (race-free). Subsequent calls after training are no-ops.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use pjson_rs::domain::ports::dictionary_store::{DictionaryStore, NoopDictionaryStore};
    /// use pjson_rs_domain::value_objects::SessionId;
    ///
    /// # tokio_test::block_on(async {
    /// let store = NoopDictionaryStore;
    /// // No-op: always succeeds without training.
    /// store.train_if_ready(SessionId::new(), b"sample".to_vec()).await.unwrap();
    /// # });
    /// ```
    fn train_if_ready<'a>(
        &'a self,
        session_id: SessionId,
        sample: Vec<u8>,
    ) -> DictionaryFuture<'a, ()>;

    /// Whether a sample for `session_id` could still contribute to training,
    /// so that callers can skip serializing one otherwise.
    fn wants_samples(&self, session_id: SessionId) -> bool;

    /// Drop the dictionary and training corpus held for `session_id`.
    ///
    /// Evicting an unknown session succeeds.
    fn evict_session<'a>(&'a self, session_id: SessionId) -> DictionaryFuture<'a, ()>;
}

/// No-op [`DictionaryStore`] that always returns `Ok(None)`.
///
/// Used by `PjsAppState::new` so the existing three-argument constructor stays
/// wire-compatible. Callers that need the dictionary endpoint must upgrade to
/// `PjsAppState::with_dictionary_store(...)` with a concrete implementation.
///
/// # Examples
///
/// ```rust
/// use pjson_rs::domain::ports::dictionary_store::NoopDictionaryStore;
/// let store = NoopDictionaryStore;
/// // NoopDictionaryStore is Send + Sync, so it can be wrapped in Arc.
/// let _: std::sync::Arc<dyn pjson_rs::domain::ports::dictionary_store::DictionaryStore> =
///     std::sync::Arc::new(store);
/// ```
#[derive(Debug, Default, Clone)]
pub struct NoopDictionaryStore;

impl DictionaryStore for NoopDictionaryStore {
    fn get_dictionary<'a>(
        &'a self,
        _: SessionId,
    ) -> DictionaryFuture<'a, Option<Arc<TrainedDictionary>>> {
        Box::pin(async { Ok(None) })
    }

    fn train_if_ready<'a>(&'a self, _: SessionId, _: Vec<u8>) -> DictionaryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn wants_samples(&self, _: SessionId) -> bool {
        false
    }

    fn evict_session<'a>(&'a self, _: SessionId) -> DictionaryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_noop_get_dictionary_returns_none() {
        let store = NoopDictionaryStore;
        let sid = SessionId::new();
        let result = store.get_dictionary(sid).await.unwrap();
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_noop_train_if_ready_is_ok() {
        let store = NoopDictionaryStore;
        let sid = SessionId::new();
        let result = store.train_if_ready(sid, b"sample data".to_vec()).await;
        assert!(result.is_ok());
    }

    #[test]
    fn test_noop_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NoopDictionaryStore>();
    }
}
