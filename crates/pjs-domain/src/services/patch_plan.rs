//! Patch planning shared by `Stream` and the WebAssembly bindings.
//!
//! A plan splits a document into the `Set` patches to send, ordered by
//! priority, and the skeleton those patches fill.

use crate::entities::frame::FramePatch;
use crate::services::{PriorityHeuristicConfig, ValueShape, compute_priority, skeleton};
use crate::value_objects::{
    JsonData, JsonPath, MAX_DESERIALIZE_DEPTH, PathSegment, Priority, allocation_size,
};
use std::collections::HashMap;

/// What a document sends at a given priority threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchPlan {
    /// The shape to send first; it holds no withheld path.
    pub skeleton: JsonData,
    /// One `Set` patch per delivered value, highest priority first.
    pub patches: Vec<(FramePatch, Priority)>,
    /// Whether any value ranked below the threshold.
    pub withheld: bool,
}

/// Plan the delivery of every value of `data` ranked at or above `threshold`.
///
/// Non-empty objects are traversed; primitives, arrays and empty objects are
/// sent whole, so that each value is delivered exactly once. Traversal stops at
/// `max_depth` object levels (capped at [`MAX_DESERIALIZE_DEPTH`]): an object
/// there is sent whole and is `null` in the skeleton.
///
/// A withheld value is absent from the skeleton, so that no placeholder can be
/// mistaken for data; so is an object with nothing left inside. A withheld root
/// that is not an object has a `null` skeleton.
///
/// Patches are ordered by priority, highest first, then by path, ascending:
/// segments are compared one by one, object keys by their UTF-8 bytes. Equal
/// inputs therefore give equal patch sequences.
///
/// # Examples
///
/// ```
/// use pjson_rs_domain::services::{PriorityHeuristicConfig, plan_patches};
/// use pjson_rs_domain::value_objects::{JsonData, Priority};
///
/// let data = JsonData::from(serde_json::json!({"id": 1, "price": 42}));
/// let plan = plan_patches(
///     &data,
///     Priority::CRITICAL,
///     &PriorityHeuristicConfig::default(),
///     64,
/// );
///
/// assert!(plan.withheld);
/// assert_eq!(plan.patches.len(), 1);
/// assert_eq!(plan.skeleton, JsonData::from(serde_json::json!({"id": 0})));
/// ```
pub fn plan_patches(
    data: &JsonData,
    threshold: Priority,
    heuristic: &PriorityHeuristicConfig,
    max_depth: usize,
) -> PatchPlan {
    let max_depth = max_depth.min(MAX_DESERIALIZE_DEPTH);
    let (patches, withheld) = extract_patches(data, threshold, heuristic, max_depth);
    let full = skeleton(data, max_depth);
    PatchPlan {
        skeleton: if withheld {
            pruned(&full, &patches)
        } else {
            full
        },
        patches,
        withheld,
    }
}

/// The patches of [`plan_patches`] without the skeleton, and whether any value
/// was withheld.
pub(crate) fn extract_patches(
    data: &JsonData,
    threshold: Priority,
    heuristic: &PriorityHeuristicConfig,
    max_depth: usize,
) -> (Vec<(FramePatch, Priority)>, bool) {
    let mut walk = Walk {
        threshold,
        heuristic,
        max_depth: max_depth.min(MAX_DESERIALIZE_DEPTH),
        path: JsonPath::root(),
        patches: Vec::new(),
    };
    let withheld = walk.visit(data);
    let mut patches = walk.patches;
    patches.sort_by_key(|p| core::cmp::Reverse(p.1));
    (patches, withheld)
}

/// Upper estimate of the bytes of the patches of a full plan of `data` without
/// their values, each owning its whole path, and the number of those patches.
///
/// Visits the same leaves as the plan itself, without building any of it.
pub(crate) fn planned_patch_bytes(data: &JsonData, max_depth: usize) -> (usize, usize) {
    fn visit(data: &JsonData, depth: usize, keys: usize, max_depth: usize) -> (usize, usize) {
        match data {
            JsonData::Object(map) if depth < max_depth && !map.is_empty() => {
                map.iter().fold((0, 0), |(bytes, leaves), (key, value)| {
                    let keys = keys.saturating_add(allocation_size(key.len()));
                    let (below, found) = visit(value, depth + 1, keys, max_depth);
                    (usize::saturating_add(bytes, below), leaves + found)
                })
            }
            _ => {
                let path = allocation_size(depth * size_of::<PathSegment>()).saturating_add(keys);
                (size_of::<FramePatch>().saturating_add(path), 1)
            }
        }
    }
    visit(data, 0, 0, max_depth)
}

/// State of one traversal: a leaf is priced on the borrowed path buffer, and
/// its parent path and value are cloned only when a patch is emitted.
struct Walk<'a> {
    threshold: Priority,
    heuristic: &'a PriorityHeuristicConfig,
    max_depth: usize,
    path: JsonPath,
    patches: Vec<(FramePatch, Priority)>,
}

impl Walk<'_> {
    /// Visits `data`, pops its segment off `self.path`, and returns whether anything was withheld.
    fn visit(&mut self, data: &JsonData) -> bool {
        if let JsonData::Object(map) = data
            && self.path.depth() < self.max_depth
            && !map.is_empty()
        {
            let mut withheld = false;
            for (_, key, value) in members_by_key(map) {
                self.path.push(PathSegment::Key(key.clone()));
                withheld |= self.visit(value);
            }
            self.path.pop();
            return withheld;
        }

        let priority = compute_priority(self.heuristic, &self.path, ValueShape::from(data));
        let withheld = priority < self.threshold;
        let segment = self.path.pop();
        if !withheld {
            let parent = self.path.segments().iter().cloned();
            let path = JsonPath::from_segments(parent.chain(segment));
            self.patches
                .push((FramePatch::set(path, data.clone()), priority));
        }
        withheld
    }
}

/// Members of `map` in key byte order, each with a scratch sort prefix.
///
/// Sorting on an inline prefix saves a key dereference per comparison. Keys that
/// tie on their first 16 bytes are prefixed again after the bytes their run
/// shares, so a long shared prefix is compared once instead of on every step.
fn members_by_key(map: &HashMap<String, JsonData>) -> Vec<Member<'_>> {
    let mut members: Vec<_> = map
        .iter()
        .map(|(key, value)| (key_prefix(key, 0), key, value))
        .collect();
    members.sort_unstable_by_key(|member| member.0);
    for tied in members.chunk_by_mut(|a, b| a.0 == b.0) {
        if tied.len() > 1 {
            let shared = shared_prefix_len(tied);
            for member in &mut *tied {
                member.0 = key_prefix(member.1, shared);
            }
            tied.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        }
    }
    members
}

/// One object member while its siblings are sorted: sort prefix, key, value.
type Member<'a> = (u128, &'a String, &'a JsonData);

/// Number of leading bytes that every key of `members` has in common.
fn shared_prefix_len(members: &[Member<'_>]) -> usize {
    let Some(((_, first, _), rest)) = members.split_first() else {
        return 0;
    };
    let mut shared = first.as_bytes();
    for (_, key, _) in rest {
        // The slice comparison is vectorised; bytes are counted only when it fails.
        if !key.as_bytes().starts_with(shared) {
            let len = shared
                .iter()
                .zip(key.as_bytes())
                .take_while(|(a, b)| a == b)
                .count();
            shared = shared.split_at(len).0;
        }
    }
    shared.len()
}

/// The 16 bytes of `key` from `start`, zero-padded, as an integer of the same order.
fn key_prefix(key: &str, start: usize) -> u128 {
    let mut prefix = [0; 16];
    let tail = key.as_bytes().get(start..).unwrap_or_default();
    for (slot, byte) in prefix.iter_mut().zip(tail) {
        *slot = *byte;
    }
    u128::from_be_bytes(prefix)
}

/// The skeleton restricted to the paths that `patches` will fill.
fn pruned(full: &JsonData, patches: &[(FramePatch, Priority)]) -> JsonData {
    let mut kept = match full {
        JsonData::Object(_) => JsonData::Object(HashMap::new()),
        _ => JsonData::Null,
    };
    for (patch, _) in patches {
        graft(&mut kept, full, patch.path().segments());
    }
    kept
}

/// Copy the value at `path` from `full` into `kept`, creating parent objects.
/// Recursion is bounded by the path length.
fn graft(kept: &mut JsonData, full: &JsonData, path: &[PathSegment]) {
    let [PathSegment::Key(key), rest @ ..] = path else {
        return;
    };
    let (JsonData::Object(kept), JsonData::Object(full)) = (kept, full) else {
        return;
    };
    let Some(child) = full.get(key) else {
        return;
    };
    if rest.is_empty() {
        kept.insert(key.clone(), child.clone());
    } else {
        let parent = kept
            .entry(key.clone())
            .or_insert_with(|| JsonData::Object(HashMap::new()));
        graft(parent, child, rest);
    }
}
