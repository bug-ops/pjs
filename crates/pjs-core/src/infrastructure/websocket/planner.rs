//! Stream planner: turns one JSON document into the ordered, pre-serialized
//! WebSocket messages a session streams.
//!
//! The plan is a list of complete message texts, so a session holds an exact,
//! capped byte count rather than a `Value` tree several times the payload
//! size, and `enqueue` forwards each text as is.
//!
//! * [`Framing::Merge`] splits an object root by top-level key into
//!   `StreamFrame`s that receivers shallow-merge; a single entry always travels
//!   whole.
//! * [`Framing::Patch`] splits any document into [`WirePatch`] operations:
//!   an object too big for a frame becomes `Set(path, {})` followed by
//!   `Merge` batches, an array `Set(path, [])` followed by `Append` batches,
//!   a string `Set(path, "")` followed by `AppendStr` chunks, recursing into
//!   children that do not fit a frame on their own. An object root is
//!   delivered by `Merge([], ..)` batches onto the receiver's initial `{}`.
//!
//! Planning is O(payload): one measuring pass records every container's
//! serialized size, then the walk consumes the sizes in the same pre-order.
//! The pass costs 24 bytes per container of transient memory, bounded by the
//! inbound message cap.

use super::protocol::{Framing, MAX_PATCH_PATH_DEPTH, StreamOptions, WirePatch, WsMessage};
use crate::serialized_len::{decimal_digits, json_len, json_str_len};
use crate::{
    domain::{JsonPath, PathSegment, Priority, SessionId},
    error::PlanError,
};
use pjson_rs_domain::services::{
    PriorityHeuristicConfig, ValueShape, compute_root_member_priority,
};
use serde_json::{Map, Value};
use std::{collections::HashMap, sync::LazyLock, time::Duration};

/// Cumulative byte budget of one connection's outgoing channel, and therefore
/// the largest message the planner may produce.
pub(super) const MAX_QUEUED_OUTGOING_BYTES: usize = 16 * 1024 * 1024;

/// Bytes a frame envelope may add around its payload or patch list.
pub(super) const ENVELOPE_RESERVE: usize = 256;

/// Most frames one plan may hold.
pub(super) const MAX_PLAN_FRAMES: usize = 4096;

/// Deepest value nesting a `StreamPatch` can carry and still decode.
///
/// serde_json refuses documents nested more than 127 levels. The envelope
/// takes four of them (message, `data`, `patches`, the patch array), so a
/// `Set` argument may nest 123 levels; a `Merge` or `Append` argument takes
/// one more level for its own container.
const MAX_PATCH_VALUE_DEPTH: usize = 123;

/// Deepest container nesting the measuring pass will recurse into; documents
/// nested deeper are refused before they can exhaust the stack.
const MEASURE_DEPTH_CAP: usize = MAX_PATCH_PATH_DEPTH + 2;

/// Default rules, built once: constructing them allocates every field name.
static HEURISTIC: LazyLock<PriorityHeuristicConfig> =
    LazyLock::new(PriorityHeuristicConfig::default);

/// Validated planning parameters derived from [`StreamOptions`].
#[derive(Debug, Clone)]
pub(super) struct PlanOptions {
    framing: Framing,
    frame_limit: usize,
    priority_mapping: Option<HashMap<String, Priority>>,
    /// Minimum pause between frames requested through `client_fps`.
    pub(super) frame_interval: Option<Duration>,
}

impl From<&StreamOptions> for PlanOptions {
    fn from(options: &StreamOptions) -> Self {
        Self {
            framing: options.framing,
            frame_limit: options.max_frame_size.get().min(MAX_QUEUED_OUTGOING_BYTES)
                - ENVELOPE_RESERVE,
            priority_mapping: options.priority_mapping.clone(),
            frame_interval: options
                .client_fps
                .map(|fps| Duration::from_secs(1) / fps.get()),
        }
    }
}

impl PlanOptions {
    /// Priority of the top-level entry `key`: its mapping, else the heuristic
    /// shared with the other transports.
    fn priority_of(&self, key: &str, value: &Value) -> Priority {
        self.priority_mapping
            .as_ref()
            .and_then(|mapping| mapping.get(key))
            .copied()
            .unwrap_or_else(|| {
                compute_root_member_priority(&HEURISTIC, key, ValueShape::from(value))
            })
    }
}

/// A session's delivery plan.
#[derive(Debug)]
pub(super) struct Plan {
    /// Complete message texts in delivery order.
    pub(super) messages: Vec<String>,
    /// Sum of the message lengths.
    pub(super) total_bytes: usize,
}

/// Plans the messages that deliver `data` to a client of `session_id`.
///
/// Every message is at most `max_frame_size` bytes unless a single unit
/// cannot be split (then it travels alone). Frames hold units of one priority
/// each; frames are ordered by priority, highest first, and stably within a
/// priority. Documents nested deeper than the wire allows are refused.
///
/// # Errors
///
/// Returns [`PlanError::UnitExceedsBudget`] when one message would exceed
/// [`MAX_QUEUED_OUTGOING_BYTES`], [`PlanError::TooManyFrames`] above
/// [`MAX_PLAN_FRAMES`] frames, [`PlanError::PlanBytesExceeded`] when the plan
/// is larger than twice the document plus the per-frame envelope reserve, and
/// [`PlanError::PathTooDeep`] for nesting beyond [`MAX_PATCH_PATH_DEPTH`].
pub(super) fn plan_stream(
    session_id: SessionId,
    data: Value,
    options: &PlanOptions,
) -> Result<Plan, PlanError> {
    let mut measured = Vec::new();
    let data_size = measure(&data, 1, &mut measured)?.size;
    let mut planner = Planner {
        options,
        measured: &measured,
        frames: Frames::new(
            session_id,
            options.frame_limit,
            data_size
                .saturating_mul(2)
                .saturating_add(MAX_PLAN_FRAMES * ENVELOPE_RESERVE),
        ),
        path: Vec::new(),
        path_bytes: 0,
    };
    match options.framing {
        Framing::Merge => planner.plan_merge(data)?,
        Framing::Patch => planner.plan_patch(data)?,
    }
    planner.frames.finish()
}

/// Total weight of one float, digits included, in the offload gate.
///
/// A float costs about 27.6 ns to plan against 4.65 ns per byte (#669), so it
/// weighs about 6 bytes however many digits it prints; the probe never formats
/// it. One more for headroom.
const FLOAT_COST: usize = 7;

/// Extra weight of one integer on top of its digits in the offload gate.
///
/// Integers parse and print through a short per-number path that costs more
/// than their digits alone (#683). Calibrated with the `websocket_controller`
/// shapes: the binding shape is `[{"a":0}]` (`small_objects`), which with
/// `ELEMENT_COST` 3 stays within 1.1x of the inline reference only from 3.
const INT_COST: usize = 3;

/// Extra weight of one array item or object entry, at any depth.
///
/// Every child is a unit the planner measures and frames on its own, which the
/// serialized size does not show (#683). Together with `INT_COST` it is bound
/// by the nested shapes `[[0]]` and `[{"a":0}]`, where a few bytes of text hide
/// several children.
const ELEMENT_COST: usize = 3;

/// Extra weight of one entry of an object root, on top of [`ELEMENT_COST`].
///
/// The Merge and Patch planners frame the entries of an object root one by
/// one. Measured with the flip-point probe of the `websocket_controller`
/// shapes: a root entry costs about 38 + 3 byte-equivalents of 3.6 ns. Binding
/// shapes: flat objects of floats first, then of `"v"` strings; at 21 the
/// float shapes planned up to 1.5x slower than the reference at the flip point.
/// 38 kept every shape within 1.06x; ranking each entry with the priority
/// heuristic (#875) made flat objects 9-12% slower per entry, hence 44 (scaled
/// from bench per-entry times, not re-probed). The 16 KiB reference stays inline.
const ROOT_ENTRY_COST: usize = 44;

/// Extra weight of one non-empty array or object below the document root.
///
/// A nested container is planned and framed as its own unit, beyond its
/// children's [`ELEMENT_COST`] (#715). Measured with the nested-object shapes
/// `[{"a":{"b":0}}; n]` to depth 4: without it they planned 1.17x-1.41x the
/// 32 KiB mixed reference; 4 keeps every shape within 0.97x, 3 left the deepest
/// at 1.04x to 1.10x depending on the reference run.
const NESTED_COST: usize = 4;

/// Per-value weights of one early-exit walk.
#[derive(Clone, Copy)]
struct Weights {
    float: usize,
    int_extra: usize,
    /// Per array item and object entry at any depth.
    element: usize,
    /// Per entry of an object root, additional to `element`.
    root_entry: usize,
    /// Once per non-empty container below the document root.
    nested: usize,
}

const SIZE_BOUND: Weights = Weights {
    float: 3,
    int_extra: 0,
    element: 0,
    root_entry: 0,
    nested: 0,
};

const PLAN_COST: Weights = Weights {
    float: FLOAT_COST,
    int_extra: INT_COST,
    element: ELEMENT_COST,
    root_entry: ROOT_ENTRY_COST,
    nested: NESTED_COST,
};

/// Whether `value` certainly serializes to more than `limit` bytes.
///
/// A certain lower bound: strings and object keys are counted exactly with
/// their escapes, `false` is 5, `true` and `null` 4, an integer its digits, a
/// float 3 (its minimum `d.d`), containers 2 plus their separators. The walk
/// stops as soon as the sum, together with 1 byte per still-pending node,
/// passes `limit`, so time and the pending stack are O(`limit`), independent
/// of the document's size, and it is stack-safe at any depth.
///
/// `true` implies the serialized length is above `limit`; the converse holds
/// for float-free documents. `false` for a document with floats means "not
/// proven over". The result is monotonic in `limit`. With `arbitrary_precision`
/// numbers the bound still holds, every number counting at least its minimum.
pub(super) fn exceeds_size(value: &Value, limit: usize) -> bool {
    exceeds(value, limit, SIZE_BOUND)
}

/// Whether planning `value` is too expensive for an async worker.
///
/// The budget is in byte-equivalents of planning time, not a size bound. A
/// scalar string, `[]` and `{}` weigh exactly their serialized bytes. Any
/// other non-empty container adds `ELEMENT_COST` per child and, when it is not
/// the document root, `NESTED_COST` once, because a nested container is planned
/// and framed as its own unit; an object root adds `ROOT_ENTRY_COST` per entry;
/// an integer weighs its digits plus `INT_COST` and a float the fixed `FLOAT_COST`. A float-free document therefore costs at
/// least its serialized size, and an entry-dense document reaches the budget at
/// a smaller size, in step with the time it takes to plan. The estimate assumes
/// the default `serde_json::Number`.
///
/// This is an estimate, not a guarantee. For the calibration shapes of the
/// `websocket_controller` bench under default (Merge) framing, the largest
/// document kept inline is estimated to plan no slower than the 32 KiB mixed
/// reference did inline before #683 (about 90 us on a quiet machine). Patch
/// framing and shapes outside the bench are not calibrated.
///
/// Time and the pending stack are O(`budget`); the result is monotonic in
/// `budget`.
pub(super) fn exceeds_plan_cost(value: &Value, budget: usize) -> bool {
    exceeds(value, budget, PLAN_COST)
}

fn exceeds(value: &Value, limit: usize, weights: Weights) -> bool {
    let mut bound = 0_usize;
    let mut pending = vec![value];
    let mut is_root = true;
    while let Some(node) = pending.pop() {
        let at_root = std::mem::take(&mut is_root);
        let root_entry = if at_root { weights.root_entry } else { 0 };
        let nested = if at_root { 0 } else { weights.nested };
        // Every pending child adds at least 1, so later ones can never be reached.
        let room = limit.saturating_sub(bound).saturating_add(1);
        let weight = match node {
            Value::String(s) => match string_size_within(s, room) {
                Some(size) => size,
                None => return true,
            },
            Value::Null | Value::Bool(true) => 4,
            Value::Bool(false) => 5,
            Value::Number(n) => number_weight(n, weights),
            Value::Array(items) => {
                pending.extend(items.iter().take(room));
                let children = items.len().saturating_mul(weights.element);
                let own = if items.is_empty() { 0 } else { nested };
                (2 + items.len().saturating_sub(1))
                    .saturating_add(children)
                    .saturating_add(own)
            }
            Value::Object(map) => {
                let per_entry = weights.element.saturating_add(root_entry);
                let own = if map.is_empty() { 0 } else { nested };
                let mut size = (2 + map.len().saturating_sub(1))
                    .saturating_add(map.len().saturating_mul(per_entry))
                    .saturating_add(own);
                for (key, child) in map.iter().take(room) {
                    let Some(key_size) = string_size_within(key, room.saturating_sub(size)) else {
                        return true;
                    };
                    size = size.saturating_add(key_size + 1);
                    pending.push(child);
                }
                size
            }
        };
        bound = bound.saturating_add(weight);
        if bound.saturating_add(pending.len()) > limit {
            return true;
        }
    }
    false
}

/// Exact serialized size of `s`, or `None` when it certainly reaches `room`.
///
/// Scans only when `s.len() + 2 < room`, so one call costs O(`room`).
fn string_size_within(s: &str, room: usize) -> Option<usize> {
    (s.len().saturating_add(2) < room).then(|| json_str_len(s))
}

/// Weight of `n`: its digits for an integer, `weights.float` for a float.
fn number_weight(n: &serde_json::Number, weights: Weights) -> usize {
    if let Some(u) = n.as_u64() {
        decimal_digits(u) + weights.int_extra
    } else if let Some(i) = n.as_i64() {
        1 + decimal_digits(i.unsigned_abs()) + weights.int_extra
    } else {
        weights.float
    }
}

#[cfg(test)]
mod gate_calibration_acceptance;
#[cfg(test)]
mod plan_cost_acceptance;
#[cfg(test)]
mod weights_acceptance;

/// Serialized size and shape of one value.
#[derive(Debug, Clone, Copy)]
struct Measure {
    /// Serialized byte length.
    size: usize,
    /// Nesting depth: 0 for a scalar, 1 for a container of scalars.
    depth: usize,
    /// Containers inside this value (self excluded); lets a walk skip it.
    span: usize,
}

/// Records one entry per container in pre-order and returns the value's
/// measure. Scalars are measured on demand and take no entry.
fn measure(value: &Value, level: usize, out: &mut Vec<Measure>) -> Result<Measure, PlanError> {
    match value {
        Value::Array(items) => {
            let slot = reserve(out, level)?;
            let (mut size, mut depth) = (2, 0);
            let before = out.len();
            for (i, item) in items.iter().enumerate() {
                let child = measure(item, level + 1, out)?;
                size += child.size + usize::from(i > 0);
                depth = depth.max(child.depth);
            }
            Ok(settle(out, slot, size, depth + 1, before))
        }
        Value::Object(map) => {
            let slot = reserve(out, level)?;
            let (mut size, mut depth) = (2, 0);
            let before = out.len();
            for (i, (key, item)) in map.iter().enumerate() {
                let child = measure(item, level + 1, out)?;
                size += json_str_len(key) + 1 + child.size + usize::from(i > 0);
                depth = depth.max(child.depth);
            }
            Ok(settle(out, slot, size, depth + 1, before))
        }
        scalar => Ok(Measure {
            size: scalar_size(scalar),
            depth: 0,
            span: 0,
        }),
    }
}

fn reserve(out: &mut Vec<Measure>, level: usize) -> Result<usize, PlanError> {
    if level > MEASURE_DEPTH_CAP {
        return Err(PlanError::PathTooDeep {
            depth: level,
            max: MAX_PATCH_PATH_DEPTH,
        });
    }
    out.push(Measure {
        size: 0,
        depth: 0,
        span: 0,
    });
    Ok(out.len() - 1)
}

fn settle(out: &mut [Measure], slot: usize, size: usize, depth: usize, before: usize) -> Measure {
    let measure = Measure {
        size,
        depth,
        span: out.len() - before,
    };
    out[slot] = measure;
    measure
}

fn scalar_size(value: &Value) -> usize {
    match value {
        Value::String(s) => json_str_len(s),
        Value::Null => 4,
        Value::Bool(true) => 4,
        Value::Bool(false) => 5,
        other => json_len(other),
    }
}

/// Content of one frame while it is being filled.
enum Content {
    Patches(Vec<WirePatch>),
    Payload(Map<String, Value>),
    Whole(Value),
}

/// A finished frame waiting to learn whether it is the last one.
struct Held {
    priority: Priority,
    content: Content,
}

/// Accumulates frames, enforcing the plan limits as they are produced.
struct Frames {
    session_id: SessionId,
    limit: usize,
    plan_bytes_cap: usize,
    messages: Vec<String>,
    total_bytes: usize,
    held: Option<Held>,
    priority: Option<Priority>,
    open: Option<Open>,
}

/// The frame being filled: one kind of content and its running serialized size.
enum Open {
    Patches {
        list: Vec<WirePatch>,
        bytes: usize,
    },
    Payload {
        map: Map<String, Value>,
        bytes: usize,
    },
}

impl Frames {
    fn new(session_id: SessionId, limit: usize, plan_bytes_cap: usize) -> Self {
        Self {
            session_id,
            limit,
            plan_bytes_cap,
            messages: Vec::new(),
            total_bytes: 0,
            held: None,
            priority: None,
            open: None,
        }
    }

    /// Starts a unit of `priority`, closing the open frame if it holds another.
    fn begin(&mut self, priority: Priority) -> Result<(), PlanError> {
        if self.priority != Some(priority) {
            self.close()?;
            self.priority = Some(priority);
        }
        Ok(())
    }

    fn push_patch(&mut self, patch: WirePatch, size: usize) -> Result<(), PlanError> {
        let full = match &self.open {
            Some(Open::Patches { bytes, .. }) => bytes + size + 1 > self.limit,
            Some(Open::Payload { .. }) => true,
            None => false,
        };
        if full {
            self.close()?;
        }
        match &mut self.open {
            Some(Open::Patches { list, bytes }) => {
                list.push(patch);
                *bytes += size + 1;
            }
            _ => {
                self.open = Some(Open::Patches {
                    list: vec![patch],
                    bytes: size,
                });
            }
        }
        Ok(())
    }

    /// `entry_size` is the serialized `"key":value` size.
    fn push_entry(
        &mut self,
        key: String,
        value: Value,
        entry_size: usize,
    ) -> Result<(), PlanError> {
        let full = match &self.open {
            Some(Open::Payload { bytes, .. }) => 2 + bytes + entry_size + 1 > self.limit,
            Some(Open::Patches { .. }) => true,
            None => false,
        };
        if full {
            self.close()?;
        }
        match &mut self.open {
            Some(Open::Payload { map, bytes }) => {
                map.insert(key, value);
                *bytes += entry_size + 1;
            }
            _ => {
                let mut map = Map::new();
                map.insert(key, value);
                self.open = Some(Open::Payload {
                    map,
                    bytes: entry_size,
                });
            }
        }
        Ok(())
    }

    /// Closes the open frame, if any.
    fn close(&mut self) -> Result<(), PlanError> {
        let priority = self.priority.unwrap_or(Priority::HIGH);
        let content = match self.open.take() {
            Some(Open::Patches { list, .. }) => Content::Patches(list),
            Some(Open::Payload { map, .. }) => Content::Payload(map),
            None => return Ok(()),
        };
        self.hold(Held { priority, content })
    }

    fn hold(&mut self, frame: Held) -> Result<(), PlanError> {
        if let Some(previous) = self.held.replace(frame) {
            self.render(previous, false)?;
        }
        Ok(())
    }

    /// Adds a frame carrying `value` as its whole payload.
    fn push_whole(&mut self, priority: Priority, value: Value) -> Result<(), PlanError> {
        self.close()?;
        self.hold(Held {
            priority,
            content: Content::Whole(value),
        })
    }

    fn render(&mut self, frame: Held, is_complete: bool) -> Result<(), PlanError> {
        let frame_id = u32::try_from(self.messages.len()).unwrap_or(u32::MAX);
        let message = match frame.content {
            Content::Patches(patches) => WsMessage::StreamPatch {
                session_id: self.session_id,
                frame_id,
                priority: frame.priority,
                patches,
                is_complete,
            },
            Content::Payload(map) => stream_frame(
                self.session_id,
                frame_id,
                frame.priority,
                Value::Object(map),
                is_complete,
            ),
            Content::Whole(value) => stream_frame(
                self.session_id,
                frame_id,
                frame.priority,
                value,
                is_complete,
            ),
        };
        let mut text = serialized(serde_json::to_string(&message))?;
        // serde_json grows its buffer by doubling; budgets count `len`, so
        // retain only what is counted.
        text.shrink_to_fit();
        if text.len() > MAX_QUEUED_OUTGOING_BYTES {
            return Err(PlanError::UnitExceedsBudget {
                size: text.len(),
                budget: MAX_QUEUED_OUTGOING_BYTES,
            });
        }
        if self.messages.len() + 1 > MAX_PLAN_FRAMES {
            return Err(PlanError::TooManyFrames {
                frames: self.messages.len() + 2,
                max: MAX_PLAN_FRAMES,
            });
        }
        self.total_bytes += text.len();
        if self.total_bytes > self.plan_bytes_cap {
            return Err(PlanError::PlanBytesExceeded {
                bytes: self.total_bytes,
                max: self.plan_bytes_cap,
            });
        }
        self.messages.push(text);
        Ok(())
    }

    fn finish(mut self) -> Result<Plan, PlanError> {
        self.close()?;
        if let Some(last) = self.held.take() {
            self.render(last, true)?;
        }
        Ok(Plan {
            messages: self.messages,
            total_bytes: self.total_bytes,
        })
    }
}

/// Maps a serialization failure to [`PlanError::Unserializable`] instead of
/// planning an empty message. Messages are built from `Value`s, so this is not
/// expected to happen.
fn serialized(result: serde_json::Result<String>) -> Result<String, PlanError> {
    result.map_err(|_| PlanError::Unserializable)
}

fn stream_frame(
    session_id: SessionId,
    frame_id: u32,
    priority: Priority,
    payload: Value,
    is_complete: bool,
) -> WsMessage {
    WsMessage::StreamFrame {
        session_id,
        frame_id,
        priority,
        payload,
        is_complete,
    }
}

struct Planner<'a> {
    options: &'a PlanOptions,
    measured: &'a [Measure],
    frames: Frames,
    path: Vec<PathSegment>,
    /// Sum of the serialized sizes of the path's segments.
    path_bytes: usize,
}

/// One entry of an object being split, with the pre-order cursor of its value.
struct Entry {
    priority: Priority,
    key: String,
    value: Value,
    cursor: usize,
}

impl Planner<'_> {
    fn limit(&self) -> usize {
        self.frames.limit
    }

    /// Size and shape of `value`, whose container entry (if it is one) sits at
    /// `cursor`, and the cursor just past it.
    fn info(&self, value: &Value, cursor: usize) -> (Measure, usize) {
        match value {
            Value::Array(_) | Value::Object(_) => {
                let m = self.measured[cursor];
                (m, cursor + 1 + m.span)
            }
            scalar => (
                Measure {
                    size: scalar_size(scalar),
                    depth: 0,
                    span: 0,
                },
                cursor,
            ),
        }
    }

    fn path_size(&self) -> usize {
        2 + self.path_bytes + self.path.len().saturating_sub(1)
    }

    /// Serialized size of `[op, path, ` plus the closing `]`, around an argument.
    fn patch_overhead(&self, op_size: usize) -> usize {
        4 + op_size + self.path_size()
    }

    fn descend(&mut self, segment: PathSegment) {
        self.path_bytes += segment_size(&segment);
        self.path.push(segment);
    }

    fn ascend(&mut self) {
        if let Some(segment) = self.path.pop() {
            self.path_bytes -= segment_size(&segment);
        }
    }

    fn wire_path(&self) -> JsonPath {
        JsonPath::from_segments(self.path.clone())
    }

    // ---- merge framing -------------------------------------------------

    fn plan_merge(&mut self, data: Value) -> Result<(), PlanError> {
        let Value::Object(map) = data else {
            return self.frames.push_whole(Priority::HIGH, data);
        };
        if map.is_empty() {
            return self.frames.push_whole(Priority::HIGH, Value::Object(map));
        }
        for entry in self.sorted_entries(map, 1) {
            self.frames.begin(entry.priority)?;
            let (m, _) = self.info(&entry.value, entry.cursor);
            let entry_size = json_str_len(&entry.key) + 1 + m.size;
            self.frames.push_entry(entry.key, entry.value, entry_size)?;
        }
        Ok(())
    }

    // ---- patch framing -------------------------------------------------

    fn plan_patch(&mut self, data: Value) -> Result<(), PlanError> {
        match data {
            Value::Object(map) if !map.is_empty() => {
                let entries = self.sorted_entries(map, 1);
                self.emit_entries(entries)
            }
            other => {
                self.frames.begin(Priority::HIGH)?;
                self.emit(other, 0).map(|_| ())
            }
        }
    }

    /// Entries of `map` (whose children's cursors start at `first`) ordered by
    /// priority, highest first, stably within a priority.
    fn sorted_entries(&self, map: Map<String, Value>, first: usize) -> Vec<Entry> {
        let mut cursor = first;
        let mut entries: Vec<Entry> = map
            .into_iter()
            .map(|(key, value)| {
                let here = cursor;
                cursor = self.info(&value, here).1;
                Entry {
                    priority: self.options.priority_of(&key, &value),
                    key,
                    value,
                    cursor: here,
                }
            })
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.priority));
        entries
    }

    /// Delivers the entries of the object at the current path: small entries
    /// in `Merge` batches, entries too big for one frame recursively.
    fn emit_entries(&mut self, entries: Vec<Entry>) -> Result<(), PlanError> {
        let overhead = self.patch_overhead(7) + 2;
        let mut batch = Map::new();
        let mut batch_bytes = 0;
        let mut batch_priority = None;
        for entry in entries {
            if batch_priority != Some(entry.priority) {
                self.flush_merge(&mut batch, &mut batch_bytes)?;
                self.frames.begin(entry.priority)?;
                batch_priority = Some(entry.priority);
            }
            let (m, _) = self.info(&entry.value, entry.cursor);
            let entry_size = json_str_len(&entry.key) + 1 + m.size;
            if overhead + entry_size <= self.limit() && m.depth < MAX_PATCH_VALUE_DEPTH {
                let add = entry_size + usize::from(!batch.is_empty());
                if overhead + batch_bytes + add > self.limit() {
                    self.flush_merge(&mut batch, &mut batch_bytes)?;
                }
                batch_bytes += entry_size + usize::from(!batch.is_empty());
                batch.insert(entry.key, entry.value);
            } else {
                self.flush_merge(&mut batch, &mut batch_bytes)?;
                self.descend(PathSegment::Key(entry.key));
                self.emit(entry.value, entry.cursor)?;
                self.ascend();
            }
        }
        self.flush_merge(&mut batch, &mut batch_bytes)
    }

    fn flush_merge(
        &mut self,
        batch: &mut Map<String, Value>,
        bytes: &mut usize,
    ) -> Result<(), PlanError> {
        if batch.is_empty() {
            return Ok(());
        }
        let size = self.patch_overhead(7) + 2 + *bytes;
        *bytes = 0;
        let patch = WirePatch::Merge {
            path: self.wire_path(),
            entries: std::mem::take(batch),
        };
        self.frames.push_patch(patch, size)
    }

    /// Delivers `value` at the current path as a `Set`, splitting it when it
    /// does not fit a frame (or the envelope's nesting allowance) whole.
    /// Returns the cursor just past the value.
    fn emit(&mut self, value: Value, cursor: usize) -> Result<usize, PlanError> {
        if self.path.len() > MAX_PATCH_PATH_DEPTH {
            return Err(PlanError::PathTooDeep {
                depth: self.path.len(),
                max: MAX_PATCH_PATH_DEPTH,
            });
        }
        let (m, next) = self.info(&value, cursor);
        let set_size = self.patch_overhead(5) + m.size;
        if set_size <= self.limit() && m.depth <= MAX_PATCH_VALUE_DEPTH {
            let patch = WirePatch::Set {
                path: self.wire_path(),
                value,
            };
            self.frames.push_patch(patch, set_size)?;
            return Ok(next);
        }
        match value {
            Value::Object(map) => {
                self.set_empty(Value::Object(Map::new()))?;
                let priority = self.frames.priority.unwrap_or(Priority::HIGH);
                let entries = map
                    .into_iter()
                    .scan(cursor + 1, |c, (key, value)| {
                        let here = *c;
                        *c = self.info(&value, here).1;
                        Some(Entry {
                            priority,
                            key,
                            value,
                            cursor: here,
                        })
                    })
                    .collect();
                self.emit_entries(entries)?;
            }
            Value::Array(items) => {
                self.set_empty(Value::Array(Vec::new()))?;
                self.emit_items(items, cursor + 1)?;
            }
            Value::String(text) => {
                self.set_empty(Value::String(String::new()))?;
                self.emit_text(&text)?;
            }
            scalar => {
                let patch = WirePatch::Set {
                    path: self.wire_path(),
                    value: scalar,
                };
                self.frames.push_patch(patch, set_size)?;
            }
        }
        Ok(next)
    }

    fn set_empty(&mut self, empty: Value) -> Result<(), PlanError> {
        let size = self.patch_overhead(5) + scalar_or_empty_size(&empty);
        let patch = WirePatch::Set {
            path: self.wire_path(),
            value: empty,
        };
        self.frames.push_patch(patch, size)
    }

    /// Appends the elements of the array at the current path in `Append`
    /// batches; an element too big for a frame is appended as `null` and then
    /// replaced by recursing into it.
    fn emit_items(&mut self, items: Vec<Value>, first: usize) -> Result<(), PlanError> {
        let overhead = self.patch_overhead(8) + 2;
        let mut batch = Vec::new();
        let mut batch_bytes = 0;
        let mut present = 0usize;
        let mut cursor = first;
        for item in items {
            let (m, next) = self.info(&item, cursor);
            if overhead + m.size <= self.limit() && m.depth < MAX_PATCH_VALUE_DEPTH {
                let add = m.size + usize::from(!batch.is_empty());
                if overhead + batch_bytes + add > self.limit() {
                    present += self.flush_append(&mut batch, &mut batch_bytes)?;
                }
                batch_bytes += m.size + usize::from(!batch.is_empty());
                batch.push(item);
            } else {
                present += self.flush_append(&mut batch, &mut batch_bytes)?;
                let patch = WirePatch::Append {
                    path: self.wire_path(),
                    values: vec![Value::Null],
                };
                self.frames.push_patch(patch, overhead + 4)?;
                self.descend(PathSegment::Index(present));
                present += 1;
                self.emit(item, cursor)?;
                self.ascend();
            }
            cursor = next;
        }
        self.flush_append(&mut batch, &mut batch_bytes)?;
        Ok(())
    }

    /// Returns how many elements the flushed batch added.
    fn flush_append(
        &mut self,
        batch: &mut Vec<Value>,
        bytes: &mut usize,
    ) -> Result<usize, PlanError> {
        if batch.is_empty() {
            return Ok(0);
        }
        let size = self.patch_overhead(8) + 2 + *bytes;
        *bytes = 0;
        let values = std::mem::take(batch);
        let added = values.len();
        let patch = WirePatch::Append {
            path: self.wire_path(),
            values,
        };
        self.frames.push_patch(patch, size)?;
        Ok(added)
    }

    /// Appends `text` to the (empty) string at the current path in chunks cut
    /// at character boundaries.
    fn emit_text(&mut self, text: &str) -> Result<(), PlanError> {
        let overhead = self.patch_overhead(12);
        let body_budget = self.limit().saturating_sub(overhead + 2);
        let mut start = 0;
        let mut chunk_bytes = 0;
        for (index, c) in text.char_indices() {
            let cost = json_str_len(c.encode_utf8(&mut [0; 4])) - 2;
            if chunk_bytes > 0 && chunk_bytes + cost > body_budget {
                self.push_chunk(&text[start..index], overhead + 2 + chunk_bytes)?;
                start = index;
                chunk_bytes = 0;
            }
            chunk_bytes += cost;
        }
        if start < text.len() {
            self.push_chunk(&text[start..], overhead + 2 + chunk_bytes)?;
        }
        Ok(())
    }

    fn push_chunk(&mut self, chunk: &str, size: usize) -> Result<(), PlanError> {
        let patch = WirePatch::AppendStr {
            path: self.wire_path(),
            text: chunk.to_owned(),
        };
        self.frames.push_patch(patch, size)
    }
}

fn segment_size(segment: &PathSegment) -> usize {
    match segment {
        PathSegment::Key(key) => json_str_len(key),
        PathSegment::Index(index) => decimal_digits(u64::try_from(*index).unwrap_or(u64::MAX)),
    }
}

fn scalar_or_empty_size(value: &Value) -> usize {
    match value {
        Value::Object(_) | Value::Array(_) => 2,
        scalar => scalar_size(scalar),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::websocket::protocol::{MaxFrameSize, apply_patch};
    use core::assert_matches;
    use pjson_rs_domain::services::compute_priority;
    use serde_json::json;
    use std::num::NonZeroU32;

    fn options(framing: Framing, max_frame_size: usize) -> PlanOptions {
        PlanOptions::from(&StreamOptions {
            framing,
            max_frame_size: MaxFrameSize::try_from(max_frame_size).unwrap(),
            ..StreamOptions::default()
        })
    }

    fn decode(plan: &Plan) -> Vec<WsMessage> {
        plan.messages
            .iter()
            .map(|text| serde_json::from_str(text).expect("planner output decodes"))
            .collect()
    }

    /// Applies a patch plan to `{}` and checks frame bookkeeping.
    fn replay(plan: &Plan) -> Value {
        let mut state = json!({});
        let messages = decode(plan);
        for (i, message) in messages.iter().enumerate() {
            let WsMessage::StreamPatch {
                frame_id,
                patches,
                is_complete,
                ..
            } = message
            else {
                panic!("expected StreamPatch");
            };
            assert_eq!(*frame_id as usize, i);
            assert_eq!(*is_complete, i + 1 == messages.len());
            for patch in patches.iter().cloned() {
                apply_patch(&mut state, patch).expect("planned patches apply");
            }
        }
        state
    }

    fn patch_round_trip(data: &Value, max_frame_size: usize) -> Plan {
        let plan = plan_stream(
            SessionId::new(),
            data.clone(),
            &options(Framing::Patch, max_frame_size),
        )
        .expect("plans");
        assert_eq!(&replay(&plan), data);
        for text in &plan.messages {
            assert!(
                text.len() <= max_frame_size,
                "{} > {max_frame_size}",
                text.len()
            );
        }
        plan
    }

    /// Deterministic xorshift so the generated documents are reproducible.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn text(&mut self, max_len: u64) -> String {
            const ALPHABET: &[char] = &[
                'a',
                'b',
                '.',
                '[',
                ']',
                '"',
                '\\',
                '\n',
                '\u{e9}',
                '\u{1f600}',
                '0',
                ' ',
                '\u{1}',
            ];
            let len = self.below(max_len);
            (0..len)
                .map(|_| ALPHABET[self.below(ALPHABET.len() as u64) as usize])
                .collect()
        }

        fn value(&mut self, depth: u32) -> Value {
            match self.below(if depth == 0 { 4 } else { 7 }) {
                0 => Value::Null,
                1 => json!(self.below(1_000_000) as i64 - 500_000),
                2 => json!(self.below(2) == 0),
                3 => Value::String(self.text(2500)),
                4 | 5 => {
                    let len = self.below(10);
                    Value::Array((0..len).map(|_| self.value(depth - 1)).collect())
                }
                _ => {
                    let len = self.below(8);
                    Value::Object(
                        (0..len)
                            .map(|_| (self.text(8), self.value(depth - 1)))
                            .collect(),
                    )
                }
            }
        }
    }

    #[test]
    fn test_generated_documents_round_trip_in_patch_framing() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..200 {
            let depth = 1 + rng.below(5) as u32;
            let data = rng.value(depth);
            let frame = 1024 + rng.below(3000) as usize;
            patch_round_trip(&data, frame);
        }
    }

    #[test]
    fn test_generated_objects_round_trip_in_merge_framing() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..100 {
            let len = 1 + rng.below(60);
            let entries: Map<String, Value> = (0..len)
                .map(|i| (format!("{}{i}", rng.text(4)), rng.value(2)))
                .collect();
            let data = Value::Object(entries);
            let plan = plan_stream(
                SessionId::new(),
                data.clone(),
                &options(Framing::Merge, 2048),
            )
            .unwrap();
            let mut merged = Map::new();
            for message in decode(&plan) {
                let WsMessage::StreamFrame {
                    payload: Value::Object(entries),
                    ..
                } = message
                else {
                    panic!("object payload expected");
                };
                merged.extend(entries);
            }
            assert_eq!(Value::Object(merged), data);
        }
    }

    #[test]
    fn test_unmapped_keys_use_the_shared_priority_heuristic() {
        let data = json!({"id": 1, "name": "n", "analytics": {"logs": ["a"]}, "reviews": [1]});
        let mut options = options(Framing::Patch, 4096);
        options.priority_mapping = Some(HashMap::from([("reviews".into(), Priority::CRITICAL)]));
        let plan = plan_stream(SessionId::new(), data.clone(), &options).unwrap();

        let mut delivered = HashMap::new();
        for message in decode(&plan) {
            let WsMessage::StreamPatch {
                priority, patches, ..
            } = message
            else {
                panic!("expected StreamPatch");
            };
            for patch in patches {
                let WirePatch::Merge { entries, .. } = patch else {
                    panic!("expected Merge");
                };
                delivered.extend(entries.into_iter().map(|(key, _)| (key, priority)));
            }
        }

        let heuristic = PriorityHeuristicConfig::default();
        for (key, value) in data.as_object().unwrap() {
            let expected = if key == "reviews" {
                Priority::CRITICAL
            } else {
                let path = JsonPath::root().append_key(key);
                compute_priority(&heuristic, &path, ValueShape::from(value))
            };
            assert_eq!(delivered[key], expected, "{key}");
        }
    }

    #[test]
    fn test_priorities_never_increase_and_frames_hold_one_priority() {
        let data = json!({"lo": "a".repeat(900), "hi": "b".repeat(900), "mid": "c".repeat(900)});
        let mut options = options(Framing::Patch, 2048);
        options.priority_mapping = Some(HashMap::from([
            ("hi".to_owned(), Priority::new(90).unwrap()),
            ("lo".to_owned(), Priority::new(10).unwrap()),
        ]));
        let plan = plan_stream(SessionId::new(), data, &options).unwrap();
        let priorities: Vec<_> = decode(&plan)
            .into_iter()
            .map(|m| match m {
                WsMessage::StreamPatch { priority, .. } => priority,
                other => panic!("{other:?}"),
            })
            .collect();
        assert!(
            priorities.windows(2).all(|w| w[0] >= w[1]),
            "{priorities:?}"
        );
        assert_eq!(priorities.first(), Some(&Priority::new(90).unwrap()));
    }

    #[test]
    fn test_envelope_fits_reserve_for_both_message_kinds() {
        let session_id = SessionId::new();
        let top = Priority::new(255).unwrap();
        let patch = WsMessage::StreamPatch {
            session_id,
            frame_id: u32::MAX,
            priority: top,
            patches: vec![],
            is_complete: false,
        };
        let frame = stream_frame(session_id, u32::MAX, top, json!(null), false);
        for message in [patch, frame] {
            let empty = serde_json::to_string(&message).unwrap().len();
            assert!(empty <= ENVELOPE_RESERVE, "{empty} > {ENVELOPE_RESERVE}");
        }
    }

    fn nested(depth: usize) -> Value {
        (1..depth).fold(json!([]), |inner, _| json!([inner]))
    }

    #[test]
    fn test_patch_value_depth_constant_is_the_decode_boundary() {
        let decodes = |depth: usize| {
            let patch = WsMessage::StreamPatch {
                session_id: SessionId::new(),
                frame_id: 0,
                priority: Priority::HIGH,
                patches: vec![WirePatch::Set {
                    path: JsonPath::root(),
                    value: nested(depth),
                }],
                is_complete: true,
            };
            serde_json::from_str::<WsMessage>(&serde_json::to_string(&patch).unwrap()).is_ok()
        };
        assert!(decodes(MAX_PATCH_VALUE_DEPTH));
        assert!(!decodes(MAX_PATCH_VALUE_DEPTH + 1));
    }

    #[test]
    fn test_value_nested_beyond_the_decode_boundary_is_decomposed() {
        let data = json!({"k": nested(MAX_PATCH_VALUE_DEPTH + 1)});

        let plan = patch_round_trip(&data, 64 * 1024);

        assert!(decode(&plan).len() == plan.messages.len());
    }

    #[test]
    fn test_document_nested_beyond_the_measure_cap_is_rejected() {
        let data = nested(MAX_PATCH_PATH_DEPTH + 3);
        let result = plan_stream(SessionId::new(), data, &options(Framing::Patch, 64 * 1024));
        assert_matches!(result, Err(PlanError::PathTooDeep { .. }), "{result:?}");
    }

    #[test]
    fn test_path_deeper_than_the_cap_is_rejected_when_a_split_needs_it() {
        let mut data = json!("x".repeat(5000));
        for _ in 0..MAX_PATCH_PATH_DEPTH + 1 {
            data = json!({"k": data});
        }
        let result = plan_stream(SessionId::new(), data, &options(Framing::Patch, 1024));
        assert_matches!(result, Err(PlanError::PathTooDeep { .. }), "{result:?}");
    }

    #[test]
    fn test_client_fps_sets_the_frame_interval() {
        let fps = StreamOptions {
            client_fps: NonZeroU32::new(4),
            ..StreamOptions::default()
        };
        assert_eq!(
            PlanOptions::from(&fps).frame_interval,
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            PlanOptions::from(&StreamOptions::default()).frame_interval,
            None
        );
    }

    #[test]
    fn test_frame_limit_is_clamped_to_the_outgoing_budget() {
        let huge = StreamOptions {
            max_frame_size: MaxFrameSize::try_from(usize::MAX).unwrap(),
            ..StreamOptions::default()
        };
        assert_eq!(
            PlanOptions::from(&huge).frame_limit,
            MAX_QUEUED_OUTGOING_BYTES - ENVELOPE_RESERVE
        );
    }

    #[test]
    fn test_merge_entry_above_the_budget_is_a_unit_error() {
        let data = json!({"huge": "x".repeat(MAX_QUEUED_OUTGOING_BYTES + 1), "small": 1});
        let result = plan_stream(SessionId::new(), data, &options(Framing::Merge, 64 * 1024));
        assert_matches!(
            result,
            Err(PlanError::UnitExceedsBudget { .. }),
            "{result:?}"
        );
    }

    #[test]
    fn test_more_than_the_frame_cap_is_rejected() {
        let data = Value::Array(
            (0..MAX_PLAN_FRAMES + 50)
                .map(|_| json!("x".repeat(900)))
                .collect(),
        );
        let result = plan_stream(SessionId::new(), data, &options(Framing::Patch, 1024));
        assert_matches!(
            result,
            Err(PlanError::TooManyFrames { .. } | PlanError::PlanBytesExceeded { .. }),
            "{result:?}"
        );
    }

    #[test]
    fn test_patch_plan_of_a_wide_document_is_linear() {
        let items: Map<String, Value> = (0..50_000)
            .map(|i| (format!("k{i:05}"), json!(0)))
            .collect();
        let data = json!({"items": items});
        let started = std::time::Instant::now();

        let plan = patch_round_trip(&data, 64 * 1024);

        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
        assert!(plan.total_bytes < 2 * serde_json::to_string(&data).unwrap().len());
    }

    #[test]
    fn test_small_scalars_and_empty_roots_are_one_frame() {
        for data in [
            json!(1),
            json!(null),
            json!("s"),
            json!([]),
            json!({}),
            json!([1, 2]),
        ] {
            for framing in [Framing::Merge, Framing::Patch] {
                let plan =
                    plan_stream(SessionId::new(), data.clone(), &options(framing, 1024)).unwrap();
                assert_eq!(plan.messages.len(), 1, "{data} {framing:?}");
                assert_eq!(plan.total_bytes, plan.messages[0].len());
            }
        }
    }

    #[test]
    fn test_plan_bytes_cap_rejects_path_amplification_below_the_frame_cap() {
        let mut data = Value::Object(
            (0..200)
                .map(|i| (format!("e{i:03}"), json!("x".repeat(600))))
                .collect(),
        );
        for _ in 0..100 {
            data = json!({ "k".repeat(60): data });
        }

        let result = plan_stream(SessionId::new(), data, &options(Framing::Patch, 1024));

        assert_matches!(
            result,
            Err(PlanError::PlanBytesExceeded { .. }),
            "{result:?}"
        );
    }

    #[test]
    fn test_serialization_failure_is_a_plan_error_not_an_empty_message() {
        let failure = serde_json::from_str::<Value>("{").unwrap_err();

        assert_eq!(serialized(Err(failure)), Err(PlanError::Unserializable));
        assert_eq!(serialized(Ok("{}".to_owned())), Ok("{}".to_owned()));
    }
}
