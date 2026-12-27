//! In-memory implementation of [`FrameStoreGat`].
//!
//! Backs the `GET /pjs/sessions/{session_id}/streams/{stream_id}/frames` HTTP
//! endpoint by retaining frames produced through `GenerateFramesCommand` so callers
//! can fetch them after the fact.
//!
//! Memory is bounded per stream by the cap passed to
//! [`InMemoryFrameStore::with_capacity`] (or the default
//! [`crate::domain::config::DEFAULT_FRAME_HISTORY_PER_STREAM`]); once reached,
//! the oldest frames are evicted FIFO. This prevents a long-lived stream from
//! growing the store without bound.
//!
//! A large deleted history is released on the blocking pool, so deletion never
//! holds an async worker for the size of the history.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::Arc;

use dashmap::DashMap;
use tokio::sync::Semaphore;

use crate::application::offload;
use crate::domain::{
    DomainResult,
    config::DEFAULT_FRAME_HISTORY_PER_STREAM,
    entities::Frame,
    ports::{FrameStoreGat, FrameStorePage},
    value_objects::{Priority, StreamId},
};

const DEFAULT_CAPACITY: NonZeroUsize = NonZeroUsize::new(DEFAULT_FRAME_HISTORY_PER_STREAM).unwrap();

/// Lock-free in-memory [`FrameStoreGat`] implementation.
///
/// Frames are stored per stream in a [`VecDeque`] in append order. Lookups
/// scan the per-stream deque under a single shard lock, so cost grows linearly
/// with frame history depth — fine for the bounded sizes we cap at.
#[derive(Debug)]
pub struct InMemoryFrameStore {
    frames: Arc<DashMap<StreamId, VecDeque<Frame>>>,
    max_frames_per_stream: NonZeroUsize,
    release_permits: Arc<Semaphore>,
}

impl InMemoryFrameStore {
    /// Create a store with the default per-stream cap
    /// ([`DEFAULT_FRAME_HISTORY_PER_STREAM`]).
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    /// Create a store that keeps at most `max_frames_per_stream` frames of each
    /// stream, evicting the oldest first.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::num::NonZeroUsize;
    /// use pjson_rs::infrastructure::InMemoryFrameStore;
    ///
    /// let store = InMemoryFrameStore::with_capacity(NonZeroUsize::new(128).unwrap());
    /// assert_eq!(store.stream_count(), 0);
    /// ```
    pub fn with_capacity(max_frames_per_stream: NonZeroUsize) -> Self {
        Self {
            frames: Arc::new(DashMap::new()),
            max_frames_per_stream,
            release_permits: offload::default_permits(),
        }
    }

    /// Number of streams that currently have frame history.
    pub fn stream_count(&self) -> usize {
        self.frames.len()
    }
}

impl Default for InMemoryFrameStore {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameStoreGat for InMemoryFrameStore {
    async fn append_frames(&self, stream_id: StreamId, frames: Vec<Frame>) -> DomainResult<()> {
        if frames.is_empty() {
            return Ok(());
        }
        let cap = self.max_frames_per_stream.get();
        let mut entry = self.frames.entry(stream_id).or_default();
        let history = entry.value_mut();
        for frame in frames {
            if history.len() >= cap {
                history.pop_front();
            }
            history.push_back(frame);
        }
        Ok(())
    }

    async fn get_frames(
        &self,
        stream_id: StreamId,
        since_sequence: Option<u64>,
        priority_filter: Option<Priority>,
        limit: Option<usize>,
    ) -> DomainResult<FrameStorePage> {
        let Some(entry) = self.frames.get(&stream_id) else {
            return Ok(FrameStorePage {
                frames: Vec::new(),
                total_matching: 0,
            });
        };
        let min_priority = priority_filter.map(|p| p.value());
        let history = entry.value();
        let mut total_matching = 0usize;
        let cap = limit.unwrap_or(usize::MAX);
        let mut out = Vec::new();
        for frame in history.iter() {
            if let Some(since) = since_sequence
                && frame.sequence() <= since
            {
                continue;
            }
            if let Some(min) = min_priority
                && frame.priority().value() < min
            {
                continue;
            }
            total_matching += 1;
            if out.len() < cap {
                out.push(frame.clone());
            }
        }
        Ok(FrameStorePage {
            frames: out,
            total_matching,
        })
    }

    async fn delete_frames_for_stream(&self, stream_id: StreamId) -> DomainResult<()> {
        // The guard of the removal is gone before the frames are released.
        if let Some((_, history)) = self.frames.remove(&stream_id) {
            let large = offload::are_frames_large(&history);
            offload::run_bounded(&self.release_permits, large, move || drop(history)).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        entities::frame::FramePatch,
        value_objects::{JsonData, JsonPath},
    };

    fn make_frame(stream_id: StreamId, sequence: u64, priority: Priority) -> Frame {
        let patch = FramePatch::set(
            JsonPath::new(format!("$.field_{sequence}")).unwrap(),
            JsonData::Integer(sequence as i64),
        );
        Frame::patch(stream_id, sequence, priority, vec![patch]).unwrap()
    }

    #[tokio::test]
    async fn appended_frames_are_returned_in_order() {
        let store = InMemoryFrameStore::new();
        let stream_id = StreamId::new();

        let frames = vec![
            make_frame(stream_id, 1, Priority::HIGH),
            make_frame(stream_id, 2, Priority::HIGH),
            make_frame(stream_id, 3, Priority::HIGH),
        ];
        store.append_frames(stream_id, frames).await.unwrap();

        let page = store.get_frames(stream_id, None, None, None).await.unwrap();
        assert_eq!(page.total_matching, 3);
        assert_eq!(
            page.frames.iter().map(Frame::sequence).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[tokio::test]
    async fn since_sequence_filter_excludes_older_frames() {
        let store = InMemoryFrameStore::new();
        let stream_id = StreamId::new();
        store
            .append_frames(
                stream_id,
                vec![
                    make_frame(stream_id, 1, Priority::HIGH),
                    make_frame(stream_id, 2, Priority::HIGH),
                    make_frame(stream_id, 3, Priority::HIGH),
                ],
            )
            .await
            .unwrap();

        let page = store
            .get_frames(stream_id, Some(1), None, None)
            .await
            .unwrap();
        assert_eq!(page.total_matching, 2);
        assert_eq!(
            page.frames.iter().map(Frame::sequence).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[tokio::test]
    async fn priority_filter_keeps_only_higher_or_equal_priority() {
        let store = InMemoryFrameStore::new();
        let stream_id = StreamId::new();
        store
            .append_frames(
                stream_id,
                vec![
                    make_frame(stream_id, 1, Priority::LOW),
                    make_frame(stream_id, 2, Priority::HIGH),
                    make_frame(stream_id, 3, Priority::CRITICAL),
                ],
            )
            .await
            .unwrap();

        let page = store
            .get_frames(stream_id, None, Some(Priority::HIGH), None)
            .await
            .unwrap();
        assert_eq!(page.total_matching, 2);
        assert_eq!(
            page.frames.iter().map(Frame::sequence).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[tokio::test]
    async fn limit_caps_returned_frames_but_not_total() {
        let store = InMemoryFrameStore::new();
        let stream_id = StreamId::new();
        store
            .append_frames(
                stream_id,
                (1..=5)
                    .map(|s| make_frame(stream_id, s, Priority::HIGH))
                    .collect(),
            )
            .await
            .unwrap();

        let page = store
            .get_frames(stream_id, None, None, Some(2))
            .await
            .unwrap();
        assert_eq!(page.frames.len(), 2);
        assert_eq!(page.total_matching, 5);
    }

    #[tokio::test]
    async fn capacity_evicts_oldest_first() {
        let store = InMemoryFrameStore::with_capacity(NonZeroUsize::new(3).unwrap());
        let stream_id = StreamId::new();
        store
            .append_frames(
                stream_id,
                (1..=5)
                    .map(|s| make_frame(stream_id, s, Priority::HIGH))
                    .collect(),
            )
            .await
            .unwrap();

        let page = store.get_frames(stream_id, None, None, None).await.unwrap();
        assert_eq!(
            page.frames.iter().map(Frame::sequence).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert_eq!(page.total_matching, 3);
    }

    #[tokio::test]
    async fn delete_frames_drops_history() {
        let store = InMemoryFrameStore::new();
        let stream_id = StreamId::new();
        store
            .append_frames(stream_id, vec![make_frame(stream_id, 1, Priority::HIGH)])
            .await
            .unwrap();

        store.delete_frames_for_stream(stream_id).await.unwrap();
        let page = store.get_frames(stream_id, None, None, None).await.unwrap();
        assert!(page.frames.is_empty());
        assert_eq!(page.total_matching, 0);
    }

    /// Without a permit only a history released inline can be deleted.
    #[tokio::test(start_paused = true)]
    async fn only_a_large_history_waits_for_a_release_permit() {
        for (values, inline) in [(10, true), (2_000, false)] {
            let mut store = InMemoryFrameStore::new();
            store.release_permits = Arc::new(Semaphore::new(0));
            let stream_id = StreamId::new();
            let data = JsonData::array(vec![JsonData::integer(1); values]);
            store
                .append_frames(stream_id, vec![Frame::skeleton(stream_id, 1, data)])
                .await
                .unwrap();

            let deleted = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                store.delete_frames_for_stream(stream_id),
            )
            .await;

            assert_eq!(deleted.is_ok(), inline, "{values} values");
            assert_eq!(store.stream_count(), 0, "{values} values");
        }
    }

    #[tokio::test]
    async fn unknown_stream_returns_empty_page() {
        let store = InMemoryFrameStore::new();
        let page = store
            .get_frames(StreamId::new(), None, None, None)
            .await
            .unwrap();
        assert!(page.frames.is_empty());
        assert_eq!(page.total_matching, 0);
    }
}
