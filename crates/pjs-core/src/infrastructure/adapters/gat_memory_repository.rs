//! GAT-based in-memory repository implementations
//!
//! Zero-cost abstractions for domain ports using Generic Associated Types.
//!
//! # Concurrency Model
//!
//! The repository stores sessions in [`InMemoryStore`](super::InMemoryStore),
//! accessed through the [`SessionStore`] alias. `InMemoryStore` is backed by
//! `DashMap`; see `generic_store.rs` for detailed consistency guarantees.
//!
//! The `*_atomic` methods on [`StreamRepositoryGat`] hold `update_with`'s per-key
//! `DashMap` shard write lock — which blocks every other session hashing to the
//! same shard, not just the target session — for the duration of their mutation
//! (see #457). That closure never `.await`s, so the hold is always CPU-bound.
//! `begin_stream_delivery_atomic` prepares the frames, a traversal proportional to
//! the source payload, outside the lock and, for a large payload, on the blocking
//! pool.
//!
//! # Iteration Consistency
//!
//! `find_sessions_by_criteria`, which iterates over multiple items, provides
//! weakly consistent results. Items added or removed during query execution may
//! or may not be included in the results. For authoritative checks on specific
//! items, use single-key lookups
//! (`find_session`, `session_exists`).

use std::cmp;
use std::mem::DropGuard;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use jiff::Timestamp;
use parking_lot::Mutex;
use tokio::sync::Semaphore;

use crate::application::offload;
use crate::domain::{
    DomainError, DomainResult,
    aggregates::{CompleteRejected, DeliveryEpoch, StreamDelivery, StreamSession},
    config::limits::{DEFAULT_MAX_RETAINED_BYTES, DEFAULT_MAX_SESSIONS},
    entities::{Frame, SourceDocument, Stream, stream::StreamConfig},
    events::{DomainEvent, SessionState},
    ports::{
        EvictedSession, OwnerFilter, SessionPagination, SessionQueryCriteria, SessionQueryResult,
        SessionSortField, SortOrder, StreamRepositoryGat, SystemTotals,
    },
    principal::Principal,
    value_objects::{Priority, SessionId, StreamId},
};

use super::generic_store::SessionStore;
use super::limits::{MAX_RESULTS_LIMIT, MAX_SCAN_LIMIT};

// ============================================================================
// Session Repository
// ============================================================================

/// GAT-based in-memory implementation of StreamRepositoryGat
///
/// Holds a bounded number of sessions whose streams retain a bounded number of
/// bytes, estimated as [`StreamSession::retained_bytes`]: saving a new session
/// or creating a stream beyond a bound fails with
/// [`DomainError::ResourceExhausted`]. Ended sessions count until
/// [`StreamRepositoryGat::evict_ended_sessions`] removes them.
///
/// Evicted sessions are reported once, so the caller of that method must own
/// every other store that holds data for them: share one frame store among all
/// handlers of a repository.
#[derive(Debug, Clone)]
pub struct GatInMemoryStreamRepository {
    store: SessionStore,
    max_sessions: NonZeroUsize,
    /// Makes the bound check and the insert of a new session one step.
    insertion: Arc<Mutex<()>>,
    /// Sum of the retained bytes of the stored sessions, plus reservations
    /// and [`Released`] documents not yet dropped.
    retained: Arc<AtomicUsize>,
    max_retained_bytes: NonZeroUsize,
    /// Bounds the deliveries prepared and the documents released on the
    /// blocking pool.
    delivery_permits: Arc<Semaphore>,
}

/// Documents a mutation took out of the stored sessions, still counted in the
/// retained total: dropping this releases them and only then their bytes.
struct Released {
    holders: Vec<Stream>,
    bytes: usize,
    retained: Arc<AtomicUsize>,
}

impl Drop for Released {
    fn drop(&mut self) {
        self.holders.clear();
        self.retained.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

/// What a session is ordered by, for one [`SessionSortField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Time(Timestamp),
    Count(u64),
}

impl SortKey {
    fn of(session: &StreamSession, field: SessionSortField) -> Self {
        match field {
            SessionSortField::CreatedAt => Self::Time(session.created_at()),
            SessionSortField::UpdatedAt => Self::Time(session.updated_at()),
            SessionSortField::StreamCount => Self::Count(session.streams().len() as u64),
            SessionSortField::TotalBytes => Self::Count(session.stats().total_bytes),
        }
    }
}

impl Default for GatInMemoryStreamRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl GatInMemoryStreamRepository {
    /// Create an empty in-memory session repository with the default bounds,
    /// [`DEFAULT_MAX_SESSIONS`] and [`DEFAULT_MAX_RETAINED_BYTES`].
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_SESSIONS, DEFAULT_MAX_RETAINED_BYTES)
    }

    /// Create an empty repository holding at most `max_sessions` sessions and
    /// `max_retained_bytes` bytes in their streams.
    ///
    /// List and stats queries scan at most
    /// [`MAX_SCAN_LIMIT`] sessions, so above it
    /// their results are incomplete.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::domain::aggregates::StreamSession;
    /// use pjson_rs::domain::aggregates::stream_session::SessionConfig;
    /// use pjson_rs::domain::config::limits::DEFAULT_MAX_RETAINED_BYTES;
    /// use pjson_rs::domain::ports::StreamRepositoryGat;
    /// use pjson_rs::infrastructure::adapters::GatInMemoryStreamRepository;
    /// use std::num::NonZeroUsize;
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let repository = GatInMemoryStreamRepository::with_limits(
    ///     NonZeroUsize::MIN,
    ///     DEFAULT_MAX_RETAINED_BYTES,
    /// );
    /// repository
    ///     .save_session(StreamSession::new(SessionConfig::default()))
    ///     .await?;
    /// let refused = repository
    ///     .save_session(StreamSession::new(SessionConfig::default()))
    ///     .await;
    /// assert!(refused.is_err());
    /// # Ok::<(), pjson_rs::domain::DomainError>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn with_limits(max_sessions: NonZeroUsize, max_retained_bytes: NonZeroUsize) -> Self {
        Self {
            store: SessionStore::new(),
            max_sessions,
            insertion: Arc::new(Mutex::new(())),
            retained: Arc::new(AtomicUsize::new(0)),
            max_retained_bytes,
            delivery_permits: offload::default_permits(),
        }
    }

    /// Count `bytes` against the retention bound before they are stored.
    fn reserve(&self, bytes: usize) -> DomainResult<()> {
        let max = self.max_retained_bytes.get();
        self.retained
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |total| {
                total.checked_add(bytes).filter(|&total| total <= max)
            })
            .map(|_| ())
            .map_err(|_| {
                DomainError::ResourceExhausted(format!("Retention limit of {max} bytes reached"))
            })
    }

    /// Replace `before` by `after` in the retained total.
    fn account(&self, before: usize, after: usize) {
        if after > before {
            self.retained.fetch_add(after - before, Ordering::SeqCst);
        } else {
            self.retained.fetch_sub(before - after, Ordering::SeqCst);
        }
    }

    /// Refuse what an empty repository could not hold either, so that no
    /// caller frees room for it in vain.
    fn ensure_fits(&self, bytes: usize) -> DomainResult<()> {
        let max = self.max_retained_bytes.get();
        if bytes > max {
            return Err(DomainError::InvalidInput(format!(
                "{bytes} bytes exceed the retention limit of {max}"
            )));
        }
        Ok(())
    }

    /// Run `f` on a stored session under its shard lock and keep the retained
    /// total current; every change of a stored session goes through here or
    /// [`Self::update_releasing`]. `f` also returns what it reserved, which is
    /// settled against what it added. `None` for an unknown session.
    fn update_reserving<T>(
        &self,
        session_id: SessionId,
        f: impl FnOnce(&mut StreamSession) -> (usize, T),
    ) -> Option<T> {
        self.store.update_with(&session_id, |session| {
            let before = session.retained_bytes();
            let (reserved, outcome) = f(session);
            self.account(before + reserved, session.retained_bytes());
            outcome
        })
    }

    /// [`Self::update_reserving`] for a change that reserves nothing.
    fn update_session<T>(
        &self,
        session_id: SessionId,
        f: impl FnOnce(&mut StreamSession) -> T,
    ) -> Option<T> {
        self.update_reserving(session_id, |session| (0, f(session)))
    }

    /// Get number of stored sessions
    pub fn session_count(&self) -> usize {
        self.store.count()
    }

    /// Clear all sessions (for testing)
    pub fn clear(&self) {
        self.store.retain(|_, session| {
            self.account(session.retained_bytes(), 0);
            false
        });
    }

    /// Get all session IDs (for testing)
    pub fn all_session_ids(&self) -> Vec<SessionId> {
        self.store.all_keys()
    }

    /// Apply `f` to the stored session for `session_id` while holding the
    /// `DashMap` shard lock for that key, so the read-modify-write is atomic
    /// with respect to any other call mutating the same session (#457).
    ///
    /// Shared by every `*_atomic` method on [`StreamRepositoryGat`] so each
    /// one only has to supply its own mutation + event-drain closure.
    fn atomic_session_update<T>(
        &self,
        session_id: SessionId,
        f: impl FnOnce(&mut StreamSession) -> DomainResult<T>,
    ) -> DomainResult<T> {
        match self.update_session(session_id, f) {
            Some(result) => result,
            None => Err(Self::session_not_found(session_id)),
        }
    }

    fn session_not_found(session_id: SessionId) -> DomainError {
        DomainError::SessionNotFound(format!("Session {session_id} not found"))
    }

    /// Second handles on the streams of `session` that still hold a document,
    /// taken under the shard lock so that a mutation does not release it there.
    fn document_holders(session: &StreamSession) -> impl Iterator<Item = Stream> {
        session
            .streams()
            .values()
            .filter(|stream| stream.source_data().is_some())
            .cloned()
    }

    /// [`Self::update_session`] for a change that drops documents and adds
    /// none: `f` collects their holders, and the bytes it frees stay counted
    /// until [`Self::release`] has dropped them. `None` for an unknown session.
    async fn update_releasing<T>(
        &self,
        session_id: SessionId,
        f: impl FnOnce(&mut StreamSession, &mut Vec<Stream>) -> T,
    ) -> Option<T> {
        let mut released = self.nothing_released();
        let outcome = self.store.update_with(&session_id, |session| {
            let before = session.retained_bytes();
            let outcome = f(session, &mut released.holders);
            released.bytes = before.saturating_sub(session.retained_bytes());
            outcome
        });
        // With nothing freed the holders are second handles: cheap to drop here.
        if released.bytes > 0 {
            self.release(released).await;
        }
        outcome
    }

    fn nothing_released(&self) -> Released {
        Released {
            holders: Vec::new(),
            bytes: 0,
            retained: self.retained.clone(),
        }
    }

    /// Drop `released` after the shard lock is gone, on the blocking pool when
    /// its documents are large together. Dropping this future releases it too.
    async fn release(&self, released: Released) {
        // Not `retained_bytes`: it counts more than releasing costs.
        let documents = released.holders.iter().filter_map(Stream::source_data);
        let large = offload::are_documents_large(documents);
        offload::run_bounded(&self.delivery_permits, large, move || drop(released)).await;
    }
}

impl StreamRepositoryGat for GatInMemoryStreamRepository {
    async fn find_session(&self, session_id: SessionId) -> DomainResult<Option<StreamSession>> {
        Ok(self.store.get(&session_id))
    }

    async fn session_owner(&self, session_id: SessionId) -> DomainResult<Option<Principal>> {
        Ok(self
            .store
            .read_with(&session_id, |session| session.owner().clone()))
    }

    async fn session_state(&self, session_id: SessionId) -> DomainResult<Option<SessionState>> {
        Ok(self
            .store
            .read_with(&session_id, |session| session.state().clone()))
    }

    async fn session_stream_ids(&self, session_id: SessionId) -> DomainResult<Vec<StreamId>> {
        Ok(self
            .store
            .read_with(&session_id, |session| {
                session.streams().iter().map(|(id, _)| id).collect()
            })
            .unwrap_or_default())
    }

    async fn read_session<T: Send>(
        &self,
        session_id: SessionId,
        read: impl FnOnce(&StreamSession) -> T + Send,
    ) -> DomainResult<Option<T>> {
        Ok(self.store.read_with(&session_id, read))
    }

    async fn save_session(&self, session: StreamSession) -> DomainResult<()> {
        let bytes = session.retained_bytes();
        self.ensure_fits(bytes)?;
        // Removals need no lock: they only lower the count.
        let _insertion = self.insertion.lock();
        if !self.store.contains_key(&session.id()) && self.store.count() >= self.max_sessions.get()
        {
            return Err(DomainError::ResourceExhausted(format!(
                "Session limit of {} reached",
                self.max_sessions
            )));
        }
        let expected = self
            .store
            .read_with(&session.id(), StreamSession::retained_bytes)
            .unwrap_or(0);
        let reserved = bytes.saturating_sub(expected);
        self.reserve(reserved)?;
        let replaced = self
            .store
            .insert(session.id(), session)
            .map_or(0, |old| old.retained_bytes());
        self.account(replaced + reserved, bytes);
        Ok(())
    }

    /// Atomically create a stream, holding the `DashMap` shard lock for
    /// `session_id` for the full read-modify-write so a concurrent mutation
    /// of the same session cannot lose an update (#457).
    async fn create_stream_atomic(
        &self,
        session_id: SessionId,
        document: SourceDocument,
        config: Option<StreamConfig>,
    ) -> DomainResult<(StreamId, Vec<DomainEvent>)> {
        let charge = document.retained_bytes();
        // Keeps a refused document alive past the shard lock.
        let held = document.clone();
        let created = self.update_reserving(session_id, |session| {
            // Decided under the shard lock, before anything is reserved or
            // retired; only the growth past the retired streams is reserved.
            let reserved = session.plan_new_stream(&document).and_then(|retired| {
                self.ensure_fits(charge)?;
                let growth = charge.saturating_sub(retired.bytes);
                self.reserve(growth)?;
                Ok(growth)
            });
            match reserved {
                Ok(growth) => {
                    let created = session
                        .create_stream_with_config(document, config)
                        .map(|stream_id| (stream_id, session.take_events().into_iter().collect()));
                    (growth, created)
                }
                Err(refused) => (0, Err(refused)),
            }
        });
        let created = created.unwrap_or_else(|| Err(Self::session_not_found(session_id)));
        if created.is_err() {
            // The charge overestimates the release cost: errs towards the blocking pool.
            let large = charge > offload::INLINE_DOCUMENT_MAX_COST;
            offload::run_bounded(&self.delivery_permits, large, move || drop(held)).await;
        }
        created
    }

    /// Atomically start a stream, holding the `DashMap` shard lock for
    /// `session_id` for the full read-modify-write so a concurrent mutation
    /// of the same session cannot lose an update (#457).
    async fn start_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        self.atomic_session_update(session_id, |session| {
            session.start_stream(stream_id)?;
            Ok(session.take_events().into_iter().collect())
        })
    }

    /// Atomically cancel a stream under the same per-session lock as
    /// [`Self::start_stream_atomic`].
    async fn cancel_stream_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<Vec<DomainEvent>> {
        self.update_releasing(session_id, |session, holders| {
            holders.extend(session.stream(stream_id).cloned());
            session.cancel_stream(stream_id)?;
            Ok(session.take_events().into_iter().collect())
        })
        .await
        .unwrap_or_else(|| Err(Self::session_not_found(session_id)))
    }

    async fn begin_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        priority_threshold: Priority,
        max_frames: std::num::NonZeroUsize,
    ) -> DomainResult<StreamDelivery> {
        let claim = self.atomic_session_update(session_id, |session| {
            session.claim_delivery(stream_id, Instant::now())
        })?;
        // Released unless a delivery is returned, also when this future is
        // dropped while the delivery is planned.
        let claimed = DropGuard::new((self, claim.epoch()), |(repository, epoch)| {
            repository.update_session(session_id, |session| {
                session.abandon_delivery(stream_id, epoch);
            });
        });
        let large = claim.source_data().is_some_and(offload::is_large);
        let delivery = offload::run_bounded(&self.delivery_permits, large, move || {
            claim.prepare(priority_threshold, max_frames)
        })
        .await?;
        DropGuard::dismiss(claimed);
        Ok(delivery)
    }

    async fn complete_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        delivery: StreamDelivery,
    ) -> DomainResult<Result<(Vec<Frame>, Vec<DomainEvent>), CompleteRejected>> {
        let stream_id = delivery.stream_id();
        let outcome = self.update_releasing(session_id, |session, holders| {
            // A second handle on the stream that the commit replaces: the
            // source document is released, and uncounted, after the lock.
            let replaced = session.stream(stream_id).cloned();
            let frames = session.complete_delivery(delivery)?;
            holders.extend(replaced);
            Ok((frames, session.take_events().into_iter().collect()))
        });
        outcome
            .await
            .unwrap_or(Err(CompleteRejected::StreamNotDeliverable))
            .map_or_else(|rejected| Ok(Err(rejected)), |done| Ok(Ok(done)))
    }

    async fn abandon_stream_delivery_atomic(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
        epoch: DeliveryEpoch,
    ) -> DomainResult<()> {
        self.update_session(session_id, |session| {
            session.abandon_delivery(stream_id, epoch);
        });
        Ok(())
    }

    async fn stream_exists(
        &self,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> DomainResult<bool> {
        Ok(self
            .store
            .read_with(&session_id, |session| session.stream(stream_id).is_some())
            .unwrap_or(false))
    }

    /// Atomically close a session, holding the `DashMap` shard lock for
    /// `session_id` for the full read-modify-write so concurrent commands
    /// on the same session cannot lose an update (#457).
    async fn close_session_atomic(&self, session_id: SessionId) -> DomainResult<Vec<DomainEvent>> {
        self.update_releasing(session_id, |session, holders| {
            holders.extend(Self::document_holders(session));
            session.close()?;
            Ok(session.take_events().into_iter().collect())
        })
        .await
        .unwrap_or_else(|| Err(Self::session_not_found(session_id)))
    }

    async fn evict_ended_sessions(&self, grace: Duration) -> DomainResult<Vec<EvictedSession>> {
        let now = Instant::now();
        let mut evicted = Vec::new();
        let mut released = self.nothing_released();
        self.store.retain(|&session_id, session| {
            if !session.is_evictable(grace, now) {
                return true;
            }
            released.bytes += session.retained_bytes();
            released.holders.extend(Self::document_holders(session));
            evicted.push(EvictedSession {
                session_id,
                stream_ids: session.streams().iter().map(|(id, _)| id).collect(),
            });
            false
        });
        self.release(released).await;
        Ok(evicted)
    }

    async fn aggregate_stats(&self, owner: OwnerFilter) -> DomainResult<SystemTotals> {
        let criteria = SessionQueryCriteria::new(owner);
        let mut totals = SystemTotals::default();
        let unvisited = self.store.visit_limited(MAX_SCAN_LIMIT, |session| {
            if criteria.matches(session) {
                totals.add(session);
            }
            ControlFlow::Continue(())
        });
        totals.scan_limit_reached = unvisited;
        Ok(totals)
    }

    /// Find sessions matching criteria with pagination.
    ///
    /// Only the sessions of the returned page are copied.
    ///
    /// # Consistency
    ///
    /// Results are weakly consistent. Sessions added or removed during query
    /// execution may or may not be included. For authoritative checks, use
    /// `session_exists()` or `find_session()` for single-session lookups.
    async fn find_sessions_by_criteria(
        &self,
        criteria: SessionQueryCriteria,
        pagination: SessionPagination,
    ) -> DomainResult<SessionQueryResult> {
        let start = Instant::now();
        let sort_field = pagination.sort_by().copied();

        // Use bounded iteration to prevent DOS
        let mut matched = Vec::new();
        let mut scan_limit_reached = self.store.visit_limited(MAX_SCAN_LIMIT, |session| {
            if !criteria.matches(session) {
                return ControlFlow::Continue(());
            }
            let key = sort_field.map(|field| SortKey::of(session, field));
            matched.push((key, session.id()));
            if matched.len() >= MAX_RESULTS_LIMIT {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        scan_limit_reached |= matched.len() >= MAX_RESULTS_LIMIT;

        let total_count = matched.len();

        if sort_field.is_some() {
            match pagination.sort_order() {
                SortOrder::Ascending => matched.sort_by_key(|&(key, _)| key),
                SortOrder::Descending => matched.sort_by_key(|&(key, _)| cmp::Reverse(key)),
            }
        }

        // A session that changed since the scan is dropped if it no longer matches.
        let sessions = matched
            .iter()
            .skip(pagination.offset())
            .take(pagination.limit())
            .filter_map(|(_, id)| {
                self.store
                    .read_with(id, |session| {
                        criteria.matches(session).then(|| session.clone())
                    })
                    .flatten()
            })
            .collect();

        let has_more = pagination.offset().saturating_add(pagination.limit()) < total_count;

        Ok(SessionQueryResult {
            sessions,
            total_count,
            has_more,
            query_duration_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
            scan_limit_reached,
        })
    }

    #[inline]
    async fn session_exists(&self, session_id: SessionId) -> DomainResult<bool> {
        Ok(self.store.contains_key(&session_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ports::OwnerFilter;
    use crate::domain::{
        aggregates::stream_session::{MaxConcurrentStreams, SessionConfig},
        entities::stream::StreamConfig,
        value_objects::{JsonData, Priority},
    };
    use core::assert_matches;
    use jiff::{SignedDuration, Timestamp};
    use std::collections::HashMap;

    #[cfg(feature = "http-server")]
    use crate::domain::principal::{AuthenticatedPrincipal, Principal, PrincipalName};

    // ===== Basic CRUD Tests =====

    #[tokio::test]
    async fn test_gat_repository_crud() {
        let repo = GatInMemoryStreamRepository::new();

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();

        repo.save_session(session.clone()).await.unwrap();

        let found = repo.find_session(session_id).await.unwrap();
        assert!(found.is_some());
        assert_eq!(found.unwrap().id(), session_id);

        repo.close_session_atomic(session_id).await.unwrap();
        repo.evict_ended_sessions(Duration::ZERO).await.unwrap();
        let not_found = repo.find_session(session_id).await.unwrap();
        assert!(not_found.is_none());
    }

    // ===== Session bound =====

    fn active_session() -> StreamSession {
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        session
    }

    #[tokio::test]
    async fn test_new_session_above_the_bound_is_refused_and_stored_ones_still_save() {
        let repo =
            GatInMemoryStreamRepository::with_limits(NonZeroUsize::MIN, DEFAULT_MAX_RETAINED_BYTES);
        let stored = active_session();
        repo.save_session(stored.clone()).await.unwrap();

        let refused = repo.save_session(active_session()).await;

        assert_matches!(refused, Err(DomainError::ResourceExhausted(_)));
        repo.save_session(stored.clone()).await.unwrap();
        repo.close_session_atomic(stored.id()).await.unwrap();
        repo.evict_ended_sessions(Duration::ZERO).await.unwrap();
        repo.save_session(active_session()).await.unwrap();
        assert_eq!(repo.session_count(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_parallel_saves_never_exceed_the_bound() {
        let repo = GatInMemoryStreamRepository::with_limits(
            NonZeroUsize::new(8).unwrap(),
            DEFAULT_MAX_RETAINED_BYTES,
        );
        let start = Arc::new(tokio::sync::Barrier::new(64));
        let mut saves = tokio::task::JoinSet::new();
        for _ in 0..64 {
            let (repo, start) = (repo.clone(), start.clone());
            saves.spawn(async move {
                start.wait().await;
                repo.save_session(active_session()).await.is_ok()
            });
        }

        let saved = saves.join_all().await.into_iter().filter(|ok| *ok).count();

        assert_eq!(saved, 8);
        assert_eq!(repo.session_count(), 8);
    }

    // ===== Retention bound =====

    fn total(repo: &GatInMemoryStreamRepository) -> usize {
        repo.retained.load(Ordering::SeqCst)
    }

    fn document() -> SourceDocument {
        JsonData::from(serde_json::json!({"a": 1, "b": "text"})).into()
    }

    async fn new_stream(
        repo: &GatInMemoryStreamRepository,
        session_id: SessionId,
    ) -> DomainResult<StreamId> {
        repo.create_stream_atomic(session_id, document(), None)
            .await
            .map(|(stream_id, _)| stream_id)
    }

    async fn started_stream(repo: &GatInMemoryStreamRepository, session_id: SessionId) -> StreamId {
        let stream_id = new_stream(repo, session_id).await.unwrap();
        repo.start_stream_atomic(session_id, stream_id)
            .await
            .unwrap();
        stream_id
    }

    fn assert_total_matches(repo: &GatInMemoryStreamRepository, session_id: SessionId) {
        let stored = repo
            .store
            .read_with(&session_id, StreamSession::retained_bytes);
        assert_eq!(Some(total(repo)), stored);
    }

    #[tokio::test]
    async fn test_retained_total_follows_every_mutation() {
        let repo = GatInMemoryStreamRepository::new();
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        assert_eq!(total(&repo), 0);

        started_stream(&repo, id).await;
        assert_total_matches(&repo, id);

        let cancelled = started_stream(&repo, id).await;
        repo.cancel_stream_atomic(id, cancelled).await.unwrap();
        assert_total_matches(&repo, id);

        let delivered = started_stream(&repo, id).await;
        let delivery = repo
            .begin_stream_delivery_atomic(id, delivered, Priority::BACKGROUND, NonZeroUsize::MIN)
            .await
            .unwrap();
        assert_total_matches(&repo, id);
        let committed = repo
            .complete_stream_delivery_atomic(id, delivery)
            .await
            .unwrap();
        assert!(committed.is_ok());
        assert_total_matches(&repo, id);

        let abandoned = started_stream(&repo, id).await;
        let delivery = repo
            .begin_stream_delivery_atomic(id, abandoned, Priority::BACKGROUND, NonZeroUsize::MIN)
            .await
            .unwrap();
        repo.abandon_stream_delivery_atomic(id, abandoned, delivery.epoch())
            .await
            .unwrap();
        assert_total_matches(&repo, id);

        let mut replacement = repo.find_session(id).await.unwrap().unwrap();
        replacement.create_stream(JsonData::Bool(true)).unwrap();
        repo.save_session(replacement).await.unwrap();
        assert_total_matches(&repo, id);

        let unknown = new_stream(&repo, SessionId::new()).await;
        assert_matches!(unknown, Err(DomainError::SessionNotFound(_)));
        assert_total_matches(&repo, id);

        repo.close_session_atomic(id).await.unwrap();
        assert_total_matches(&repo, id);
        assert!(new_stream(&repo, id).await.is_err());
        assert_total_matches(&repo, id);

        repo.evict_ended_sessions(Duration::ZERO).await.unwrap();
        assert_eq!(total(&repo), 0);

        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        new_stream(&repo, id).await.unwrap();
        repo.clear();
        assert_eq!(total(&repo), 0);
    }

    #[tokio::test]
    async fn test_nothing_is_stored_above_the_retention_bound() {
        let bound = NonZeroUsize::new(2 * document().retained_bytes()).unwrap();
        let repo = GatInMemoryStreamRepository::with_limits(DEFAULT_MAX_SESSIONS, bound);
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        new_stream(&repo, id).await.unwrap();
        new_stream(&repo, id).await.unwrap();

        let refused_stream = new_stream(&repo, id).await;
        let mut carrying = active_session();
        carrying.create_stream(JsonData::Null).unwrap();
        let refused_session = repo.save_session(carrying).await;

        assert_matches!(refused_stream, Err(DomainError::ResourceExhausted(_)));
        assert_matches!(refused_session, Err(DomainError::ResourceExhausted(_)));
        assert_eq!(repo.session_count(), 1);
        assert_eq!(total(&repo), bound.get());
    }

    #[tokio::test]
    async fn test_document_above_the_session_bound_is_invalid_even_above_the_total() {
        let repo = GatInMemoryStreamRepository::new();
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        // Charged above 1 GiB; the memory is reserved and never touched.
        let huge = JsonData::String(String::with_capacity(600 << 20));

        let refused = repo.create_stream_atomic(id, huge.into(), None).await;

        assert_matches!(refused, Err(DomainError::InvalidInput(_)));
        assert_eq!(total(&repo), 0);
    }

    #[tokio::test]
    async fn test_only_the_growth_beyond_the_retired_streams_is_reserved() {
        // Charged for 120 MiB each while unfinished and 60 MiB once finished; the
        // memory is reserved and never touched.
        let large = || SourceDocument::from(JsonData::String(String::with_capacity(60 << 20)));
        let bound = NonZeroUsize::new(250 << 20).unwrap();
        let repo = GatInMemoryStreamRepository::with_limits(DEFAULT_MAX_SESSIONS, bound);
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        for _ in 0..3 {
            let (stream_id, _) = repo.create_stream_atomic(id, large(), None).await.unwrap();
            repo.start_stream_atomic(id, stream_id).await.unwrap();
            deliver(&repo, id, stream_id).await;
        }

        // Its whole charge does not fit in the rest of the total; what it adds
        // after the oldest stream is retired does.
        let created = repo.create_stream_atomic(id, large(), None).await;

        assert!(created.is_ok(), "{created:?}");
        assert_total_matches(&repo, id);
    }

    #[tokio::test]
    async fn test_what_exceeds_the_whole_total_is_invalid() {
        let bound = NonZeroUsize::new(document().retained_bytes() - 1).unwrap();
        let repo = GatInMemoryStreamRepository::with_limits(DEFAULT_MAX_SESSIONS, bound);
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();

        let stream = new_stream(&repo, id).await;
        let mut carrying = active_session();
        carrying
            .create_stream_with_config(document(), None)
            .unwrap();
        let session = repo.save_session(carrying).await;

        assert_matches!(stream, Err(DomainError::InvalidInput(_)));
        assert_matches!(session, Err(DomainError::InvalidInput(_)));
        assert_eq!(total(&repo), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_parallel_creates_never_exceed_the_retention_bound() {
        let bound = NonZeroUsize::new(8 * document().retained_bytes()).unwrap();
        let repo = GatInMemoryStreamRepository::with_limits(DEFAULT_MAX_SESSIONS, bound);
        let start = Arc::new(tokio::sync::Barrier::new(64));
        let mut creates = tokio::task::JoinSet::new();
        for _ in 0..64 {
            let session = active_session();
            let id = session.id();
            repo.save_session(session).await.unwrap();
            let (repo, start) = (repo.clone(), start.clone());
            creates.spawn(async move {
                start.wait().await;
                new_stream(&repo, id).await.is_ok()
            });
        }

        let created = creates
            .join_all()
            .await
            .into_iter()
            .filter(|ok| *ok)
            .count();

        assert_eq!(created, 8);
        assert_eq!(total(&repo), bound.get());
    }

    // ===== StreamRepositoryGat Tests: find_sessions_by_criteria =====

    #[tokio::test]
    async fn test_find_sessions_by_criteria_empty() {
        let repo = GatInMemoryStreamRepository::new();

        // Empty criteria should return all sessions
        let criteria = SessionQueryCriteria::new(OwnerFilter::Any);
        let pagination = SessionPagination::default();

        let result = repo
            .find_sessions_by_criteria(criteria, pagination)
            .await
            .unwrap();

        assert_eq!(result.sessions.len(), 0);
        assert_eq!(result.total_count, 0);
        assert!(!result.has_more);
        assert!(!result.scan_limit_reached);
    }

    #[tokio::test]
    async fn test_find_sessions_by_criteria_state_filter() {
        let repo = GatInMemoryStreamRepository::new();

        // Create sessions in different states
        let mut active_session = StreamSession::new(SessionConfig::default());
        active_session.activate().unwrap();
        let active_id = active_session.id();
        repo.save_session(active_session).await.unwrap();

        let inactive_session = StreamSession::new(SessionConfig::default());
        repo.save_session(inactive_session).await.unwrap();

        // Filter by Active state
        let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
            .states(vec![crate::domain::events::SessionState::Active])
            .build()
            .unwrap();
        let pagination = SessionPagination::default();

        let result = repo
            .find_sessions_by_criteria(criteria, pagination)
            .await
            .unwrap();

        assert_eq!(result.total_count, 1);
        assert_eq!(result.sessions[0].id(), active_id);
    }

    #[tokio::test]
    async fn test_find_sessions_by_criteria_time_range() {
        let repo = GatInMemoryStreamRepository::new();

        // Create a session
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        repo.save_session(session).await.unwrap();

        // Filter by time range - should find the session
        let now = Timestamp::now();
        let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
            .created_after(now - SignedDuration::from_hours(1))
            .created_before(now + SignedDuration::from_hours(1))
            .build()
            .unwrap();
        let pagination = SessionPagination::default();

        let result = repo
            .find_sessions_by_criteria(criteria, pagination)
            .await
            .unwrap();

        assert_eq!(result.total_count, 1);

        // Filter by future time range - should find nothing
        let criteria_future = SessionQueryCriteria::builder(OwnerFilter::Any)
            .created_after(now + SignedDuration::from_hours(1))
            .build()
            .unwrap();
        let result_future = repo
            .find_sessions_by_criteria(criteria_future, SessionPagination::default())
            .await
            .unwrap();

        assert_eq!(result_future.total_count, 0);
    }

    #[tokio::test]
    async fn test_find_sessions_by_criteria_stream_count() {
        let repo = GatInMemoryStreamRepository::new();

        // Create session with streams
        let mut session_with_streams = StreamSession::new(SessionConfig::default());
        session_with_streams.activate().unwrap();
        session_with_streams
            .create_stream(JsonData::String("test1".to_string()))
            .unwrap();
        session_with_streams
            .create_stream(JsonData::String("test2".to_string()))
            .unwrap();
        let session_with_streams_id = session_with_streams.id();
        repo.save_session(session_with_streams).await.unwrap();

        // Create session without streams
        let mut session_no_streams = StreamSession::new(SessionConfig::default());
        session_no_streams.activate().unwrap();
        repo.save_session(session_no_streams).await.unwrap();

        // Filter by min_stream_count
        let criteria = SessionQueryCriteria::builder(OwnerFilter::Any)
            .min_stream_count(2)
            .build()
            .unwrap();
        let result = repo
            .find_sessions_by_criteria(criteria, SessionPagination::default())
            .await
            .unwrap();

        assert_eq!(result.total_count, 1);
        assert_eq!(result.sessions[0].id(), session_with_streams_id);

        // Filter by max_stream_count
        let criteria_max = SessionQueryCriteria::builder(OwnerFilter::Any)
            .max_stream_count(1)
            .build()
            .unwrap();
        let result_max = repo
            .find_sessions_by_criteria(criteria_max, SessionPagination::default())
            .await
            .unwrap();

        assert_eq!(result_max.total_count, 1);
    }

    #[tokio::test]
    async fn test_find_sessions_by_criteria_pagination() {
        let repo = GatInMemoryStreamRepository::new();

        // Create 5 sessions
        for _ in 0..5 {
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            repo.save_session(session).await.unwrap();
        }

        // Test offset and limit
        let pagination = SessionPagination::new(2, 2).unwrap();

        let result = repo
            .find_sessions_by_criteria(SessionQueryCriteria::new(OwnerFilter::Any), pagination)
            .await
            .unwrap();

        assert_eq!(result.sessions.len(), 2);
        assert_eq!(result.total_count, 5);
        assert!(result.has_more); // 2 + 2 < 5
    }

    #[tokio::test]
    async fn test_find_sessions_by_criteria_sorting() {
        let repo = GatInMemoryStreamRepository::new();

        // Create sessions with different stream counts
        let mut session1 = StreamSession::new(SessionConfig::default());
        session1.activate().unwrap();
        session1
            .create_stream(JsonData::String("s1".to_string()))
            .unwrap();
        repo.save_session(session1).await.unwrap();

        let mut session2 = StreamSession::new(SessionConfig::default());
        session2.activate().unwrap();
        session2
            .create_stream(JsonData::String("s2".to_string()))
            .unwrap();
        session2
            .create_stream(JsonData::String("s3".to_string()))
            .unwrap();
        session2
            .create_stream(JsonData::String("s4".to_string()))
            .unwrap();
        let session2_id = session2.id();
        repo.save_session(session2).await.unwrap();

        // Sort by stream_count descending
        let pagination = SessionPagination::new(0, 50)
            .unwrap()
            .with_sort(SessionSortField::StreamCount, SortOrder::Descending);

        let result = repo
            .find_sessions_by_criteria(SessionQueryCriteria::new(OwnerFilter::Any), pagination)
            .await
            .unwrap();

        assert_eq!(result.sessions.len(), 2);
        assert_eq!(result.sessions[0].id(), session2_id); // Session with most streams first
    }

    /// Deterministic clock for ordering assertions across sort-field
    /// variants — `StreamSession::with_time_provider` stores the provider and
    /// uses it for both `created_at` and `updated_at`, so sequential
    /// `StreamSession::new` calls (real wall-clock, no guaranteed spacing)
    /// would make `CreatedAt`/`UpdatedAt` ordering assertions flaky.
    struct ManualTimeProvider {
        now: std::sync::Mutex<jiff::Timestamp>,
    }

    impl ManualTimeProvider {
        fn new(start: jiff::Timestamp) -> Self {
            Self {
                now: std::sync::Mutex::new(start),
            }
        }

        fn advance(&self, duration: SignedDuration) {
            *self.now.lock().unwrap() += duration;
        }
    }

    impl crate::domain::ports::TimeProvider for ManualTimeProvider {
        fn now(&self) -> jiff::Timestamp {
            *self.now.lock().unwrap()
        }
    }

    #[tokio::test]
    async fn test_sort_by_created_at_both_orders() {
        let repo = GatInMemoryStreamRepository::new();
        let clock = std::sync::Arc::new(ManualTimeProvider::new(jiff::Timestamp::UNIX_EPOCH));

        let mut earlier =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        earlier.activate().unwrap();
        let earlier_id = earlier.id();
        repo.save_session(earlier).await.unwrap();

        clock.advance(SignedDuration::from_secs(10));
        let mut later = StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        later.activate().unwrap();
        let later_id = later.id();
        repo.save_session(later).await.unwrap();

        let ascending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::CreatedAt, SortOrder::Ascending),
            )
            .await
            .unwrap();
        assert_eq!(ascending.sessions[0].id(), earlier_id);
        assert_eq!(ascending.sessions[1].id(), later_id);

        let descending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::CreatedAt, SortOrder::Descending),
            )
            .await
            .unwrap();
        assert_eq!(descending.sessions[0].id(), later_id);
        assert_eq!(descending.sessions[1].id(), earlier_id);
    }

    #[tokio::test]
    async fn test_sort_by_updated_at_both_orders() {
        let repo = GatInMemoryStreamRepository::new();
        let clock = std::sync::Arc::new(ManualTimeProvider::new(jiff::Timestamp::UNIX_EPOCH));

        // Both sessions created at the same instant so only the later mutation
        // of `touched` can distinguish `updated_at` ordering.
        let mut untouched =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        untouched.activate().unwrap();
        let untouched_id = untouched.id();
        repo.save_session(untouched).await.unwrap();

        let mut touched =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        touched.activate().unwrap();
        let touched_id = touched.id();

        clock.advance(SignedDuration::from_secs(10));
        touched
            .create_stream(JsonData::String("advance updated_at".to_string()))
            .unwrap();
        repo.save_session(touched).await.unwrap();

        let ascending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::UpdatedAt, SortOrder::Ascending),
            )
            .await
            .unwrap();
        assert_eq!(ascending.sessions[0].id(), untouched_id);
        assert_eq!(ascending.sessions[1].id(), touched_id);

        let descending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::UpdatedAt, SortOrder::Descending),
            )
            .await
            .unwrap();
        assert_eq!(descending.sessions[0].id(), touched_id);
        assert_eq!(descending.sessions[1].id(), untouched_id);
    }

    #[tokio::test]
    async fn test_sort_by_total_bytes_both_orders() {
        use crate::domain::value_objects::Priority;

        let repo = GatInMemoryStreamRepository::new();

        let mut heavy = StreamSession::new(SessionConfig::default());
        heavy.activate().unwrap();
        let heavy_stream = heavy
            .create_stream(JsonData::String(
                "hello world payload, quite a few bytes here".to_string(),
            ))
            .unwrap();
        heavy.start_stream(heavy_stream).unwrap();
        let delivery = heavy
            .claim_delivery(heavy_stream, Instant::now())
            .unwrap()
            .prepare(Priority::LOW, std::num::NonZeroUsize::new(100).unwrap())
            .unwrap();
        heavy.complete_delivery(delivery).unwrap();
        let heavy_id = heavy.id();

        let mut empty = StreamSession::new(SessionConfig::default());
        empty.activate().unwrap();
        let empty_id = empty.id();

        assert!(heavy.stats().total_bytes > empty.stats().total_bytes);

        repo.save_session(heavy).await.unwrap();
        repo.save_session(empty).await.unwrap();

        let ascending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::TotalBytes, SortOrder::Ascending),
            )
            .await
            .unwrap();
        assert_eq!(ascending.sessions[0].id(), empty_id);
        assert_eq!(ascending.sessions[1].id(), heavy_id);

        let descending = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::new(0, 50)
                    .unwrap()
                    .with_sort(SessionSortField::TotalBytes, SortOrder::Descending),
            )
            .await
            .unwrap();
        assert_eq!(descending.sessions[0].id(), heavy_id);
        assert_eq!(descending.sessions[1].id(), empty_id);
    }

    // ===== StreamRepositoryGat Tests: session_exists =====

    #[tokio::test]
    async fn test_session_exists_true() {
        let repo = GatInMemoryStreamRepository::new();

        let session = StreamSession::new(SessionConfig::default());
        let session_id = session.id();
        repo.save_session(session).await.unwrap();

        let exists = repo.session_exists(session_id).await.unwrap();

        assert!(exists);
    }

    #[tokio::test]
    async fn test_session_exists_false() {
        let repo = GatInMemoryStreamRepository::new();

        let missing_session_id = SessionId::new();
        let exists = repo.session_exists(missing_session_id).await.unwrap();

        assert!(!exists);
    }

    // ===== Bounded iteration tests =====

    #[tokio::test]
    async fn test_find_sessions_uses_bounded_iteration() {
        let repo = GatInMemoryStreamRepository::new();

        // Create enough sessions to verify bounded iteration is used
        // (though we can't easily hit MAX_SCAN_LIMIT in tests without performance impact)
        for _ in 0..10 {
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            repo.save_session(session).await.unwrap();
        }

        let result = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::default(),
            )
            .await
            .unwrap();

        assert_eq!(result.total_count, 10);
        assert!(!result.scan_limit_reached);
    }

    #[tokio::test]
    async fn test_find_sessions_returns_matching_sessions() {
        let repo = GatInMemoryStreamRepository::new();

        for _ in 0..5 {
            let mut session = StreamSession::new(SessionConfig::default());
            session.activate().unwrap();
            repo.save_session(session).await.unwrap();
        }

        let result = repo
            .find_sessions_by_criteria(
                SessionQueryCriteria::new(OwnerFilter::Any),
                SessionPagination::default(),
            )
            .await
            .unwrap();
        assert_eq!(result.sessions.len(), 5);
    }

    // ===== stream completion concurrency tests (#457, #458) =====

    /// Deliver a streaming stream and return the events of the commit.
    async fn deliver(
        repo: &GatInMemoryStreamRepository,
        session_id: SessionId,
        stream_id: StreamId,
    ) -> Vec<DomainEvent> {
        let delivery = repo
            .begin_stream_delivery_atomic(
                session_id,
                stream_id,
                Priority::BACKGROUND,
                NonZeroUsize::MIN,
            )
            .await
            .unwrap();
        let (_, events) = repo
            .complete_stream_delivery_atomic(session_id, delivery)
            .await
            .unwrap()
            .unwrap();
        events
    }

    // A plain `#[tokio::test]` runs on the `current_thread` flavor: the
    // spawned tasks below are cooperatively scheduled on one OS thread and,
    // since the critical sections have no `.await`
    // point, none of them can actually interleave — the test would pass
    // against the old racy load-mutate-save implementation too. A real
    // multi-thread runtime plus a `Barrier` releasing every task at once is
    // required to force genuine concurrent entry into `update_with`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_concurrent_deliveries_lose_no_update() {
        use std::sync::Arc;

        let repo = Arc::new(GatInMemoryStreamRepository::new());

        const N: usize = 50;
        let mut session = StreamSession::new(SessionConfig {
            max_concurrent_streams: MaxConcurrentStreams::try_from(N).unwrap(),
            ..SessionConfig::default()
        });
        session.activate().unwrap();
        let session_id = session.id();

        let mut stream_ids = Vec::with_capacity(N);
        for _ in 0..N {
            let stream_id = session
                .create_stream(JsonData::String("test".to_string()))
                .unwrap();
            session.start_stream(stream_id).unwrap();
            stream_ids.push(stream_id);
        }
        // Drain the StreamStarted events accumulated above so each
        // completion below returns exactly the one event it produced.
        let _ = session.take_events();
        repo.save_session(session).await.unwrap();

        // Complete every stream concurrently against the same session. A
        // load-mutate-save race would silently drop some of these updates.
        // The barrier holds every task at the starting line so they all
        // arrive at `update_with` for the same session_id at once, instead
        // of the runtime happening to run them one after another.
        let barrier = Arc::new(tokio::sync::Barrier::new(N));
        let handles: Vec<_> = stream_ids
            .into_iter()
            .map(|stream_id| {
                let repo = Arc::clone(&repo);
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    barrier.wait().await;
                    deliver(&repo, session_id, stream_id).await.len()
                })
            })
            .collect();

        let mut total_events = 0;
        for handle in handles {
            total_events += handle.await.unwrap();
        }
        // `FramesBatched` and `StreamCompleted` for each delivery.
        assert_eq!(total_events, 2 * N);

        let session = repo.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(session.stats().completed_streams, N as u64);
        assert_eq!(session.stats().active_streams, 0);
        assert!(session.stats().average_stream_duration_ms.is_finite());
        assert!(session.stats().recent_avg_duration_ms.is_finite());
    }

    /// Regression test for the tester's cross-command gap: making completion
    /// atomic against itself is not enough, a start racing a completion on the
    /// same session via a load-mutate-save cycle would lose one side's
    /// `SessionStats` update. Both go through the same per-session lock.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn test_concurrent_start_and_complete_on_same_session_lose_no_update() {
        use std::sync::Arc;

        let repo = Arc::new(GatInMemoryStreamRepository::new());

        const N: usize = 30;
        let mut session = StreamSession::new(SessionConfig {
            max_concurrent_streams: MaxConcurrentStreams::try_from(N * 2).unwrap(),
            ..SessionConfig::default()
        });
        session.activate().unwrap();
        let session_id = session.id();

        // N streams to be started then completed concurrently.
        let mut to_complete = Vec::with_capacity(N);
        for _ in 0..N {
            let stream_id = session
                .create_stream(JsonData::String("test".to_string()))
                .unwrap();
            session.start_stream(stream_id).unwrap();
            to_complete.push(stream_id);
        }
        // N more streams, left in `Preparing`, to be started concurrently.
        let mut to_start = Vec::with_capacity(N);
        for _ in 0..N {
            to_start.push(
                session
                    .create_stream(JsonData::String("test".to_string()))
                    .unwrap(),
            );
        }
        let _ = session.take_events();
        repo.save_session(session).await.unwrap();

        let barrier = Arc::new(tokio::sync::Barrier::new(N * 2));
        let mut handles = Vec::with_capacity(N * 2);
        for stream_id in to_complete {
            let repo = Arc::clone(&repo);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                deliver(&repo, session_id, stream_id).await;
            }));
        }
        for stream_id in to_start {
            let repo = Arc::clone(&repo);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                repo.start_stream_atomic(session_id, stream_id)
                    .await
                    .unwrap();
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }

        let session = repo.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(session.stats().total_streams, (N * 2) as u64);
        assert_eq!(session.stats().completed_streams, N as u64);
        // Every stream counts toward `active_streams` from creation until it
        // terminates (see `StreamSession::create_stream`); only the N
        // completed above have terminated.
        assert_eq!(session.stats().active_streams, N as u64);
    }

    #[tokio::test]
    async fn test_create_stream_atomic_creates_stream_and_applies_config() {
        let repo = GatInMemoryStreamRepository::new();

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        // Drain the SessionActivated event so the assertion below only
        // counts events this call itself produces.
        let _ = session.take_events();
        let session_id = session.id();
        repo.save_session(session).await.unwrap();

        let custom_config = StreamConfig {
            priority_rules: HashMap::from([("id".to_string(), Priority::CRITICAL)]),
        };
        let (stream_id, events) = repo
            .create_stream_atomic(
                session_id,
                JsonData::String("test".to_string()).into(),
                Some(custom_config.clone()),
            )
            .await
            .unwrap();

        assert_eq!(events.len(), 2); // StreamCreated + StreamConfigUpdated
        let session = repo.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(session.stats().total_streams, 1);
        assert_eq!(
            session.stream(stream_id).unwrap().config().priority_rules,
            custom_config.priority_rules
        );
    }

    #[tokio::test]
    async fn test_create_stream_atomic_returns_session_not_found() {
        let repo = GatInMemoryStreamRepository::new();

        let result = repo
            .create_stream_atomic(
                SessionId::new(),
                JsonData::String("test".to_string()).into(),
                None,
            )
            .await;

        assert_matches!(result.unwrap_err(), DomainError::SessionNotFound(_));
    }

    #[tokio::test]
    async fn test_start_stream_atomic_returns_session_not_found() {
        let repo = GatInMemoryStreamRepository::new();

        let result = repo
            .start_stream_atomic(SessionId::new(), StreamId::new())
            .await;

        assert_matches!(result.unwrap_err(), DomainError::SessionNotFound(_));
    }

    #[tokio::test]
    async fn test_begin_stream_delivery_atomic_returns_session_not_found() {
        let repo = GatInMemoryStreamRepository::new();

        let result = repo
            .begin_stream_delivery_atomic(
                SessionId::new(),
                StreamId::new(),
                Priority::HIGH,
                std::num::NonZeroUsize::new(10).unwrap(),
            )
            .await;

        assert_matches!(result.unwrap_err(), DomainError::SessionNotFound(_));
    }

    #[tokio::test]
    async fn test_stream_delivery_commits_frames_and_events() {
        let repo = GatInMemoryStreamRepository::new();

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        let source_data: JsonData = serde_json::json!({
            "id": "abc",
            "items": [1, 2, 3, 4, 5]
        })
        .into();
        let stream_id = session.create_stream(source_data).unwrap();
        session.start_stream(stream_id).unwrap();
        let _ = session.take_events();
        repo.save_session(session).await.unwrap();

        let delivery = repo
            .begin_stream_delivery_atomic(
                session_id,
                stream_id,
                Priority::BACKGROUND,
                std::num::NonZeroUsize::new(16).unwrap(),
            )
            .await
            .unwrap();
        let (frames, events) = repo
            .complete_stream_delivery_atomic(session_id, delivery)
            .await
            .unwrap()
            .unwrap();

        assert!(!frames.is_empty());
        assert_eq!(events.len(), 2); // FramesBatched, StreamCompleted

        let session = repo.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(session.stats().total_frames, frames.len() as u64);
        assert!(session.stats().total_bytes > 0);
    }

    #[tokio::test]
    async fn test_stream_exists() {
        let repo = GatInMemoryStreamRepository::new();
        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        let mut finish = || {
            let id = session.create_stream(JsonData::Null).unwrap();
            session.cancel_stream(id).unwrap();
            id
        };
        let evicted = finish();
        let mut kept = evicted;
        for _ in 0..crate::domain::config::MAX_FINISHED_STREAMS_PER_SESSION {
            kept = finish();
        }
        repo.save_session(session).await.unwrap();

        assert!(repo.stream_exists(session_id, kept).await.unwrap());
        assert!(!repo.stream_exists(session_id, evicted).await.unwrap());
        assert!(!repo.stream_exists(SessionId::new(), kept).await.unwrap());
    }

    #[tokio::test]
    async fn test_close_session_atomic_closes_and_returns_events() {
        let repo = GatInMemoryStreamRepository::new();

        let mut session = StreamSession::new(SessionConfig::default());
        session.activate().unwrap();
        let session_id = session.id();
        let _ = session.take_events();
        repo.save_session(session).await.unwrap();

        let events = repo.close_session_atomic(session_id).await.unwrap();
        assert_eq!(events.len(), 1); // SessionClosed

        let session = repo.find_session(session_id).await.unwrap().unwrap();
        assert_eq!(
            session.state(),
            &crate::domain::events::SessionState::Completed
        );
    }

    #[tokio::test]
    async fn test_close_session_atomic_returns_session_not_found() {
        let repo = GatInMemoryStreamRepository::new();

        let result = repo.close_session_atomic(SessionId::new()).await;

        assert_matches!(result.unwrap_err(), DomainError::SessionNotFound(_));
    }

    // ===== Statistics, paging and offload =====

    // An authenticated principal is only constructed by the HTTP auth layers.
    #[cfg(feature = "http-server")]
    #[tokio::test]
    async fn test_aggregate_stats_cover_only_the_sessions_of_the_owner() {
        let repo = GatInMemoryStreamRepository::new();
        let alice = Principal::Authenticated(AuthenticatedPrincipal::api_key(
            PrincipalName::new("alice").unwrap(),
        ));
        for owner in [&alice, &alice, &Principal::Anonymous] {
            let session = active_session().with_owner(owner.clone());
            let id = session.id();
            repo.save_session(session).await.unwrap();
            started_stream(&repo, id).await;
        }

        let mine = repo
            .aggregate_stats(OwnerFilter::Only(alice))
            .await
            .unwrap();
        let all = repo.aggregate_stats(OwnerFilter::Any).await.unwrap();

        assert_eq!(
            (mine.sessions, mine.streams, mine.active_streams),
            (2, 2, 2)
        );
        assert_eq!(all.sessions, 3);
        assert!(!all.scan_limit_reached);
    }

    #[tokio::test]
    async fn test_a_sorted_page_is_cut_from_every_match() {
        let repo = GatInMemoryStreamRepository::new();
        for streams in [2, 0, 3, 1] {
            let session = active_session();
            let id = session.id();
            repo.save_session(session).await.unwrap();
            for _ in 0..streams {
                new_stream(&repo, id).await.unwrap();
            }
        }
        let pagination = SessionPagination::new(1, 2)
            .unwrap()
            .with_sort(SessionSortField::StreamCount, SortOrder::Descending);

        let page = repo
            .find_sessions_by_criteria(SessionQueryCriteria::new(OwnerFilter::Any), pagination)
            .await
            .unwrap();

        let counts: Vec<_> = page.sessions.iter().map(|s| s.streams().len()).collect();
        assert_eq!(counts, [2, 1]);
        assert_eq!((page.total_count, page.has_more), (4, true));
    }

    /// Without a permit only a document planned inline can be delivered.
    #[tokio::test(start_paused = true)]
    async fn test_only_a_large_document_waits_for_a_delivery_permit() {
        for (items, inline) in [(10, true), (2_000, false)] {
            let mut repo = GatInMemoryStreamRepository::new();
            repo.delivery_permits = Arc::new(Semaphore::new(0));
            let session = active_session();
            let id = session.id();
            repo.save_session(session).await.unwrap();
            let data = JsonData::array(vec![JsonData::integer(1); items]);
            let (stream_id, _) = repo
                .create_stream_atomic(id, data.into(), None)
                .await
                .unwrap();
            repo.start_stream_atomic(id, stream_id).await.unwrap();

            let delivery = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                repo.begin_stream_delivery_atomic(
                    id,
                    stream_id,
                    Priority::BACKGROUND,
                    NonZeroUsize::MIN,
                ),
            )
            .await;

            assert_eq!(delivery.is_ok(), inline, "{items} items");

            if !inline {
                // The dropped attempt left no claim behind.
                repo.delivery_permits = offload::default_permits();
                let retried = repo
                    .begin_stream_delivery_atomic(
                        id,
                        stream_id,
                        Priority::BACKGROUND,
                        NonZeroUsize::MIN,
                    )
                    .await;
                assert!(retried.is_ok(), "{retried:?}");
            }
        }
    }

    /// The commit releases the source document of a large stream on the
    /// blocking pool, so without a permit only a small one commits.
    #[tokio::test(start_paused = true)]
    async fn test_only_a_large_source_document_waits_for_a_permit_on_commit() {
        // About 1 KB: far below the limit, though the stream's retained size,
        // with its overhead and predicted frames, is above it.
        let records: Vec<_> = (0..20)
            .map(|id| serde_json::json!({"id": id, "name": "item", "score": 1.5, "ok": true}))
            .collect();
        for (data, inline) in [
            (JsonData::array(vec![JsonData::integer(1); 10]), true),
            (
                JsonData::from(serde_json::json!({ "items": records })),
                true,
            ),
            (JsonData::array(vec![JsonData::integer(1); 2_000]), false),
        ] {
            let case = serde_json::to_string(&data).unwrap().len();
            let mut repo = GatInMemoryStreamRepository::new();
            let session = active_session();
            let id = session.id();
            repo.save_session(session).await.unwrap();
            let (stream_id, _) = repo
                .create_stream_atomic(id, data.into(), None)
                .await
                .unwrap();
            repo.start_stream_atomic(id, stream_id).await.unwrap();
            let delivery = repo
                .begin_stream_delivery_atomic(
                    id,
                    stream_id,
                    Priority::BACKGROUND,
                    NonZeroUsize::MIN,
                )
                .await
                .unwrap();
            repo.delivery_permits = Arc::new(Semaphore::new(0));

            let committed = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                repo.complete_stream_delivery_atomic(id, delivery),
            )
            .await;

            assert_eq!(committed.is_ok(), inline, "{case}-byte document");
        }
    }

    #[tokio::test]
    async fn test_narrow_reads_follow_the_stored_session() {
        let repo = GatInMemoryStreamRepository::new();
        let session = active_session();
        let id = session.id();
        assert_eq!(repo.session_state(id).await.unwrap(), None);
        assert_eq!(repo.session_stream_ids(id).await.unwrap(), []);
        repo.save_session(session).await.unwrap();
        let first = new_stream(&repo, id).await.unwrap();
        let second = new_stream(&repo, id).await.unwrap();

        let mut stream_ids = repo.session_stream_ids(id).await.unwrap();
        stream_ids.sort_by_key(ToString::to_string);
        let mut created = [first, second];
        created.sort_by_key(ToString::to_string);
        assert_eq!(stream_ids, created);
        assert_eq!(
            repo.session_state(id).await.unwrap(),
            Some(SessionState::Active)
        );

        repo.close_session_atomic(id).await.unwrap();
        assert_eq!(
            repo.session_state(id).await.unwrap(),
            Some(SessionState::Completed)
        );
    }

    #[derive(Debug, Clone, Copy)]
    enum Refusal {
        UnknownSession,
        ClosedSession,
        NoRoom,
    }

    /// Regression test for #1056: a refused document is released after the
    /// shard lock, on the blocking pool, so without a permit only the refusal
    /// of a small one returns.
    #[tokio::test]
    async fn test_only_a_large_refused_document_waits_for_a_permit() {
        for refusal in [
            Refusal::UnknownSession,
            Refusal::ClosedSession,
            Refusal::NoRoom,
        ] {
            for (items, inline) in [(10, true), (2_000, false)] {
                let data = JsonData::array(vec![JsonData::integer(1); items]);
                let document = SourceDocument::from(data);
                let bound = NonZeroUsize::new(document.retained_bytes()).unwrap();
                let mut repo =
                    GatInMemoryStreamRepository::with_limits(DEFAULT_MAX_SESSIONS, bound);
                let session = active_session();
                let mut target = session.id();
                repo.save_session(session).await.unwrap();
                match refusal {
                    Refusal::UnknownSession => target = SessionId::new(),
                    Refusal::ClosedSession => {
                        repo.close_session_atomic(target).await.unwrap();
                    }
                    Refusal::NoRoom => {
                        repo.create_stream_atomic(target, document.clone(), None)
                            .await
                            .unwrap();
                    }
                }
                repo.delivery_permits = Arc::new(Semaphore::new(0));

                let mut created = std::pin::pin!(repo.create_stream_atomic(target, document, None));
                let first = futures::poll!(created.as_mut());

                assert_eq!(first.is_ready(), inline, "{refusal:?}, {items} items");
                if !inline {
                    repo.delivery_permits.add_permits(1);
                    assert!(created.await.is_err(), "{refusal:?}");
                }
            }
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Release {
        Cancel,
        Close,
        Evict,
    }

    /// A repository without a release permit, holding one session with
    /// `streams` documents of `values` values, ready for `release`.
    async fn awaiting_release(
        release: Release,
        values: usize,
        streams: usize,
    ) -> (GatInMemoryStreamRepository, SessionId, StreamId) {
        let mut repo = GatInMemoryStreamRepository::new();
        repo.delivery_permits = Arc::new(Semaphore::new(0));
        let clock = Arc::new(ManualTimeProvider::new(Timestamp::UNIX_EPOCH));
        let mut session =
            StreamSession::with_time_provider(SessionConfig::default(), clock.clone());
        session.activate().unwrap();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        let mut last = None;
        for _ in 0..streams {
            let data = JsonData::array(vec![JsonData::integer(1); values]);
            let (stream_id, _) = repo
                .create_stream_atomic(id, data.into(), None)
                .await
                .unwrap();
            last = Some(stream_id);
        }
        if matches!(release, Release::Evict) {
            clock.advance(SignedDuration::from_hours(48));
        }
        (repo, id, last.unwrap())
    }

    async fn run_release(
        repo: &GatInMemoryStreamRepository,
        release: Release,
        session_id: SessionId,
        stream_id: StreamId,
    ) {
        match release {
            Release::Cancel => {
                repo.cancel_stream_atomic(session_id, stream_id)
                    .await
                    .unwrap();
            }
            Release::Close => {
                repo.close_session_atomic(session_id).await.unwrap();
            }
            Release::Evict => {
                repo.evict_ended_sessions(Duration::ZERO).await.unwrap();
            }
        }
    }

    /// Cancel, close and eviction release large documents on the blocking pool,
    /// after the shard lock is gone: without a permit they stay pending with the
    /// mutation already visible.
    #[tokio::test]
    async fn test_only_large_documents_wait_for_a_permit_on_release() {
        for release in [Release::Cancel, Release::Close, Release::Evict] {
            // Two documents of 600 values are large only together.
            let cases: &[(usize, usize, bool)] = match release {
                Release::Cancel => &[(10, 1, true), (2_000, 1, false)],
                Release::Close | Release::Evict => {
                    &[(600, 1, true), (600, 2, false), (2_000, 1, false)]
                }
            };
            for &(values, streams, inline) in cases {
                let (repo, id, stream_id) = awaiting_release(release, values, streams).await;

                let mut released = std::pin::pin!(run_release(&repo, release, id, stream_id));
                let done = futures::poll!(released.as_mut()).is_ready();

                assert_eq!(done, inline, "{release:?}: {streams} x {values} values");
                let stored = repo.find_session(id).await.unwrap();
                match release {
                    Release::Cancel => assert_eq!(stored.unwrap().stats().active_streams, 0),
                    Release::Close => assert!(!stored.unwrap().is_active()),
                    Release::Evict => assert!(stored.is_none()),
                }
            }
        }
    }

    /// Bytes stay counted while their document waits to be released, and are
    /// returned whether the release runs or its future is dropped.
    #[tokio::test]
    async fn test_documents_count_until_they_are_released() {
        for release in [Release::Cancel, Release::Close, Release::Evict] {
            for abandoned in [false, true] {
                let (repo, id, stream_id) = awaiting_release(release, 2_000, 1).await;
                let charged = total(&repo);

                let mut released = Box::pin(run_release(&repo, release, id, stream_id));
                assert!(futures::poll!(released.as_mut()).is_pending());
                assert_eq!(total(&repo), charged, "{release:?} waiting");

                if abandoned {
                    drop(released);
                } else {
                    repo.delivery_permits.add_permits(1);
                    released.await;
                }

                let stored = repo
                    .store
                    .read_with(&id, StreamSession::retained_bytes)
                    .unwrap_or(0);
                assert!(stored < charged);
                assert_eq!(total(&repo), stored, "{release:?}, abandoned: {abandoned}");
            }
        }
    }

    /// A committed delivery drops the source document: its bytes stay counted
    /// until it is released.
    #[tokio::test]
    async fn test_a_delivered_document_counts_until_it_is_released() {
        let mut repo = GatInMemoryStreamRepository::new();
        let session = active_session();
        let id = session.id();
        repo.save_session(session).await.unwrap();
        let data = JsonData::array(vec![JsonData::integer(1); 2_000]);
        let (stream_id, _) = repo
            .create_stream_atomic(id, data.into(), None)
            .await
            .unwrap();
        repo.start_stream_atomic(id, stream_id).await.unwrap();
        let delivery = repo
            .begin_stream_delivery_atomic(id, stream_id, Priority::BACKGROUND, NonZeroUsize::MIN)
            .await
            .unwrap();
        let charged = total(&repo);
        repo.delivery_permits = Arc::new(Semaphore::new(0));

        let mut committed = std::pin::pin!(repo.complete_stream_delivery_atomic(id, delivery));
        assert!(futures::poll!(committed.as_mut()).is_pending());
        assert_eq!(total(&repo), charged);

        repo.delivery_permits.add_permits(1);
        committed.await.unwrap().unwrap();

        assert!(total(&repo) < charged);
        assert_total_matches(&repo, id);
    }

    #[tokio::test]
    async fn test_eviction_returns_the_bytes_of_every_session() {
        let repo = GatInMemoryStreamRepository::new();
        for _ in 0..2 {
            let session = active_session();
            let id = session.id();
            repo.save_session(session).await.unwrap();
            new_stream(&repo, id).await.unwrap();
            repo.close_session_atomic(id).await.unwrap();
        }
        assert!(total(&repo) > 0);

        let evicted = repo.evict_ended_sessions(Duration::ZERO).await.unwrap();

        assert_eq!(evicted.len(), 2);
        assert_eq!(total(&repo), 0);
    }
}
