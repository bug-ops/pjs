//! Streaming API for progressive frame delivery in WebAssembly.
//!
//! This module provides a callback-based streaming interface that allows
//! JavaScript applications to receive frames progressively as they are
//! generated, enabling immediate UI updates for high-priority data.
//!
//! # Example
//!
//! ```javascript
//! import { PriorityStream } from 'pjs-wasm';
//!
//! const stream = new PriorityStream();
//!
//! stream.onFrame((frame) => {
//!     console.log('Received frame:', frame.type, 'priority:', frame.priority);
//!     updateUI(frame);
//! });
//!
//! stream.onComplete((stats) => {
//!     console.log('Stream complete:', stats);
//! });
//!
//! stream.onError((error) => {
//!     console.error('Stream error:', error);
//! });
//!
//! stream.start('{"id": 1, "name": "Alice", "bio": "..."}');
//! ```

use crate::priority_assignment::PriorityAssigner;
use crate::priority_config::PriorityConfigBuilder;
use crate::security::{SecurityConfig, validate_input_size, validate_json_structure};
use crate::utils::to_js;
use pjson_rs_domain::entities::Frame;
use pjson_rs_domain::entities::frame::FrameType;
use pjson_rs_domain::value_objects::{JsonData, Priority, StreamId};
use serde::{Deserialize, Serialize};
use tsify::Tsify;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_CALLBACK_TYPES: &str = r#"
export type FrameCallback = (frame: FrameData) => void;
export type StreamStatsCallback = (stats: StreamStats) => void;
export type ErrorCallback = (error: string) => void;
"#;

/// Statistics about a completed stream.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[serde(rename_all = "camelCase")]
pub struct StreamStats {
    /// Total number of frames generated
    pub total_frames: u32,
    /// Number of patch frames
    pub patch_frames: u32,
    /// Total bytes processed
    pub bytes_processed: u32,
    /// Time taken in milliseconds
    pub duration_ms: f64,
}

/// Frame data exposed to JavaScript.
///
/// This struct wraps frame information in a JavaScript-friendly format.
/// The `type` field contains one of: `"skeleton"`, `"patch"`, `"complete"`, `"error"`.
/// The `payload` field contains the frame data as a JSON string.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
pub struct FrameData {
    /// Frame type: "skeleton", "patch", "complete", or "error"
    #[serde(rename = "type")]
    pub frame_type: String,
    /// Frame sequence number
    pub sequence: u64,
    /// Priority level (1-255)
    pub priority: u8,
    /// Frame payload as JSON string
    pub payload: String,
}

impl From<&Frame> for FrameData {
    fn from(frame: &Frame) -> Self {
        let frame_type = match frame.frame_type() {
            FrameType::Skeleton => "skeleton".to_string(),
            FrameType::Patch => "patch".to_string(),
            FrameType::Complete => "complete".to_string(),
            FrameType::Error => "error".to_string(),
            _ => "unknown".to_string(),
        };

        let payload = serde_json::to_string(frame.body()).unwrap_or_else(|_| "null".to_string());

        Self {
            frame_type,
            sequence: frame.sequence(),
            priority: frame.priority().value(),
            payload,
        }
    }
}

/// Priority-based streaming parser for WebAssembly.
///
/// This class provides a callback-based streaming interface that delivers
/// frames progressively based on their priority. High-priority frames are
/// delivered first, allowing immediate UI updates.
///
/// # Features
///
/// - Callback-based frame delivery (`onFrame`, `onComplete`, `onError`)
/// - Configurable priority thresholds
/// - Stream statistics tracking
/// - Custom priority configuration support
/// - **Security limits** to prevent DoS attacks
///
/// # Example
///
/// ```javascript
/// const stream = new PriorityStream();
///
/// stream.onFrame((frame) => {
///     if (frame.type === 'skeleton') {
///         renderSkeleton(JSON.parse(frame.payload));
///     } else if (frame.type === 'patch') {
///         applyPatch(JSON.parse(frame.payload));
///     }
/// });
///
/// stream.start(jsonString);
/// ```
#[wasm_bindgen]
pub struct PriorityStream {
    priority_assigner: PriorityAssigner,
    min_priority: u8,
    security_config: SecurityConfig,
    on_frame: Option<js_sys::Function>,
    on_complete: Option<js_sys::Function>,
    on_error: Option<js_sys::Function>,
}

#[wasm_bindgen]
impl PriorityStream {
    /// Create a new PriorityStream with default configuration.
    ///
    /// # Example
    ///
    /// ```javascript
    /// const stream = new PriorityStream();
    /// ```
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            priority_assigner: PriorityAssigner::new(),
            min_priority: 1,
            security_config: SecurityConfig::default(),
            on_frame: None,
            on_complete: None,
            on_error: None,
        }
    }

    /// Create a PriorityStream with custom priority configuration.
    ///
    /// Takes the builder by reference so the same `PriorityConfigBuilder`
    /// instance can also be applied to a `PjsParser` via `withConfig`.
    ///
    /// # Arguments
    ///
    /// * `config_builder` - Custom priority configuration
    ///
    /// # Example
    ///
    /// ```javascript
    /// const config = new PriorityConfigBuilder()
    ///     .addCriticalField('user_id');
    /// const stream = PriorityStream.withConfig(config);
    /// ```
    #[wasm_bindgen(js_name = withConfig)]
    pub fn with_config(config_builder: &PriorityConfigBuilder) -> Self {
        let config = config_builder.build_internal();
        Self {
            priority_assigner: PriorityAssigner::with_config(config),
            min_priority: 1,
            security_config: SecurityConfig::default(),
            on_frame: None,
            on_complete: None,
            on_error: None,
        }
    }

    /// Set custom security limits.
    ///
    /// Takes the config by reference so the same `SecurityConfig` instance
    /// can also be applied to a `PjsParser` via `withSecurityConfig`.
    ///
    /// # Arguments
    ///
    /// * `config` - Security configuration with custom limits
    ///
    /// # Example
    ///
    /// ```javascript
    /// const security = new SecurityConfig()
    ///     .setMaxJsonSize(5 * 1024 * 1024)  // 5 MB
    ///     .setMaxDepth(32);
    /// stream.setSecurityConfig(security);
    /// ```
    #[wasm_bindgen(js_name = setSecurityConfig)]
    pub fn set_security_config(&mut self, config: &SecurityConfig) {
        self.security_config = config.clone();
    }

    /// Set the minimum priority threshold.
    ///
    /// Frames with priority below this threshold will not be delivered.
    ///
    /// # Arguments
    ///
    /// * `priority` - Minimum priority (1-255)
    ///
    /// # Example
    ///
    /// ```javascript
    /// stream.setMinPriority(50); // Only deliver MEDIUM and above
    /// ```
    #[wasm_bindgen(js_name = setMinPriority)]
    pub fn set_min_priority(&mut self, priority: u8) -> Result<(), JsValue> {
        if priority == 0 {
            return Err(JsValue::from_str("Priority must be between 1 and 255"));
        }
        self.min_priority = priority;
        Ok(())
    }

    /// Register a callback for frame events.
    ///
    /// The callback receives a `FrameData` object for each generated frame.
    /// An exception it throws stops delivery and is re-thrown by `start`.
    ///
    /// # Arguments
    ///
    /// * `callback` - `(frame: FrameData) => void`
    ///
    /// # Example
    ///
    /// ```javascript
    /// stream.onFrame((frame) => {
    ///     console.log(`Frame ${frame.sequence}: ${frame.type}`);
    /// });
    /// ```
    #[wasm_bindgen(js_name = onFrame)]
    pub fn on_frame(&mut self, callback: js_sys::Function) {
        self.on_frame = Some(callback);
    }

    /// Register a callback for stream completion.
    ///
    /// The callback receives a `StreamStats` object with statistics.
    ///
    /// # Arguments
    ///
    /// * `callback` - `(stats: StreamStats) => void`
    ///
    /// # Example
    ///
    /// ```javascript
    /// stream.onComplete((stats) => {
    ///     console.log(`Completed in ${stats.durationMs}ms`);
    /// });
    /// ```
    #[wasm_bindgen(js_name = onComplete)]
    pub fn on_complete(&mut self, callback: js_sys::Function) {
        self.on_complete = Some(callback);
    }

    /// Register a callback for errors.
    ///
    /// The callback receives the message of a failure of the stream itself. An
    /// exception thrown by `onFrame` or `onComplete` is not reported here.
    ///
    /// # Arguments
    ///
    /// * `callback` - `(error: string) => void`
    ///
    /// # Example
    ///
    /// ```javascript
    /// stream.onError((error) => {
    ///     console.error('Stream error:', error);
    /// });
    /// ```
    #[wasm_bindgen(js_name = onError)]
    pub fn on_error(&mut self, callback: js_sys::Function) {
        self.on_error = Some(callback);
    }

    /// Start streaming frames from JSON data.
    ///
    /// This method parses the JSON, generates frames ordered by priority,
    /// and delivers them via the registered callbacks.
    ///
    /// # Arguments
    ///
    /// * `json_str` - JSON string to parse and stream
    ///
    /// # Errors
    ///
    /// Throws the failure message when the input is rejected, after passing it
    /// to `onError`. Throws the callback's own exception when a callback
    /// throws; delivery stops there, so no further callback runs.
    ///
    /// # Example
    ///
    /// ```javascript
    /// stream.start('{"id": 1, "name": "Alice", "bio": "..."}');
    /// ```
    #[wasm_bindgen]
    pub fn start(&self, json_str: &str) -> Result<(), JsValue> {
        let start_time = js_sys::Date::now();
        let bytes_processed = json_str.len() as u32;

        // Security: Validate input size
        if let Err(e) = validate_input_size(json_str, &self.security_config) {
            return Err(self.fail(&e.to_string()));
        }

        // Parse JSON
        let value: serde_json::Value =
            serde_json::from_str(json_str).map_err(|e| self.fail(&format!("Parse error: {e}")))?;

        // Security: Validate array/object sizes at every nesting level
        if let Err(e) = validate_json_structure(&value, &self.security_config) {
            return Err(self.fail(&e.to_string()));
        }

        let json_data: JsonData = value.into();

        // Generate stream ID
        let stream_id = StreamId::from_string("00000000-0000-0000-0000-000000000001")
            .map_err(|e| JsValue::from_str(&format!("StreamId error: {:?}", e)))?;

        // Generate frames
        let min_priority = Priority::new(self.min_priority)
            .map_err(|e| JsValue::from_str(&format!("Invalid priority: {:?}", e)))?;

        let frames = self
            .generate_frames_internal(&json_data, stream_id, min_priority)
            .map_err(|e| self.fail(&e))?;

        // Deliver frames via callbacks
        let mut patch_count = 0u32;
        for frame in &frames {
            if matches!(frame.frame_type(), FrameType::Patch) {
                patch_count += 1;
            }
            invoke(self.on_frame.as_ref(), &FrameData::from(frame))?;
        }

        // Calculate duration
        let duration_ms = js_sys::Date::now() - start_time;

        // Emit completion
        let stats = StreamStats {
            total_frames: frames.len() as u32,
            patch_frames: patch_count,
            bytes_processed,
            duration_ms,
        };
        invoke(self.on_complete.as_ref(), &stats)
    }

    /// Internal frame generation (reused from parser)
    pub(crate) fn generate_frames_internal(
        &self,
        data: &JsonData,
        stream_id: StreamId,
        min_priority: Priority,
    ) -> Result<Vec<Frame>, String> {
        crate::frame_generation::generate_frames(
            &self.priority_assigner,
            data,
            stream_id,
            min_priority,
            self.security_config.max_depth(),
        )
    }

    /// Reports `message` to `onError` and returns what `start` must throw.
    fn fail(&self, message: &str) -> JsValue {
        invoke(self.on_error.as_ref(), &message)
            .err()
            .unwrap_or_else(|| JsValue::from_str(message))
    }
}

/// Calls `callback`, if registered, with `value`; returns whatever it throws.
fn invoke<T: Serialize>(callback: Option<&js_sys::Function>, value: &T) -> Result<(), JsValue> {
    if let Some(callback) = callback {
        callback.call1(&JsValue::NULL, &to_js(value)?)?;
    }
    Ok(())
}

impl Default for PriorityStream {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priority_stream_creation() {
        let stream = PriorityStream::new();
        assert_eq!(stream.min_priority, 1);
    }

    #[test]
    fn test_set_min_priority() {
        let mut stream = PriorityStream::new();
        assert!(stream.set_min_priority(50).is_ok());
        assert_eq!(stream.min_priority, 50);
    }

    // Note: test_set_min_priority_invalid is in wasm_tests since it uses JsValue

    #[test]
    fn test_stream_stats_fields() {
        let stats = StreamStats {
            total_frames: 5,
            patch_frames: 3,
            bytes_processed: 1024,
            duration_ms: 10.5,
        };

        assert_eq!(stats.total_frames, 5);
        assert_eq!(stats.patch_frames, 3);
        assert_eq!(stats.bytes_processed, 1024);
        assert!((stats.duration_ms - 10.5).abs() < 0.001);
    }

    #[test]
    fn test_frame_data_from_frame() {
        let stream_id = StreamId::new();
        let skeleton_data = JsonData::Object(std::collections::HashMap::new());
        let frame = Frame::skeleton(stream_id, 0, skeleton_data);

        let frame_data = FrameData::from(&frame);
        assert_eq!(frame_data.frame_type, "skeleton");
        assert_eq!(frame_data.sequence, 0);
    }

    #[test]
    fn test_generate_frames_internal() {
        let stream = PriorityStream::new();
        let stream_id = StreamId::new();

        let mut obj = std::collections::HashMap::new();
        obj.insert("id".to_string(), JsonData::Integer(1));
        obj.insert("name".to_string(), JsonData::String("Test".to_string()));
        let data = JsonData::Object(obj);

        let frames = stream
            .generate_frames_internal(&data, stream_id, Priority::LOW)
            .expect("Frame generation failed");

        assert!(frames.len() >= 3); // skeleton + patches + complete
        assert!(matches!(frames[0].frame_type(), FrameType::Skeleton));
        assert!(matches!(
            frames.last().unwrap().frame_type(),
            FrameType::Complete
        ));
    }

    #[test]
    fn test_frame_data_serde_roundtrip() {
        let original = FrameData {
            frame_type: "skeleton".to_string(),
            sequence: 42,
            priority: 100,
            payload: r#"{"id":1}"#.to_string(),
        };

        let json = serde_json::to_string(&original).expect("serialize failed");
        let restored: FrameData = serde_json::from_str(&json).expect("deserialize failed");

        assert_eq!(restored.frame_type, original.frame_type);
        assert_eq!(restored.sequence, original.sequence);
        assert_eq!(restored.priority, original.priority);
        assert_eq!(restored.payload, original.payload);
    }

    #[test]
    fn test_frame_data_serde_type_field_rename() {
        let frame_data = FrameData {
            frame_type: "patch".to_string(),
            sequence: 1,
            priority: 50,
            payload: "null".to_string(),
        };

        let json = serde_json::to_string(&frame_data).expect("serialize failed");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse failed");
        assert_eq!(value["type"], "patch");
        assert!(value.get("frame_type").is_none());
    }

    #[test]
    fn test_stream_stats_serde_camel_case() {
        let stats = StreamStats {
            total_frames: 3,
            patch_frames: 1,
            bytes_processed: 512,
            duration_ms: 5.0,
        };

        let json = serde_json::to_string(&stats).expect("serialize failed");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse failed");
        assert_eq!(value["totalFrames"], 3);
        assert_eq!(value["patchFrames"], 1);
        assert!(value.get("total_frames").is_none());
    }
}

#[cfg(test)]
#[cfg(target_arch = "wasm32")]
mod wasm_tests {
    use super::*;
    use wasm_bindgen_test::*;

    #[wasm_bindgen_test]
    fn test_priority_stream_start() {
        let stream = PriorityStream::new();
        let result = stream.start(r#"{"id": 1, "name": "Alice"}"#);
        assert!(result.is_ok());
    }

    #[wasm_bindgen_test]
    fn test_set_min_priority_invalid() {
        let mut stream = PriorityStream::new();
        assert!(stream.set_min_priority(0).is_err());
    }

    #[wasm_bindgen_test]
    fn test_priority_stream_invalid_json() {
        let stream = PriorityStream::new();
        let result = stream.start(r#"{"invalid"#);
        assert!(result.is_err());
    }

    #[wasm_bindgen_test]
    fn test_stream_with_config() {
        let config = PriorityConfigBuilder::new().add_critical_field("user_id".to_string());
        let stream = PriorityStream::with_config(&config);
        let result = stream.start(r#"{"user_id": 123}"#);
        assert!(result.is_ok());
    }

    #[wasm_bindgen_test]
    fn test_security_config_shared_between_parser_and_stream() {
        // Regression test for #404: a single SecurityConfig instance must be
        // usable by both PjsParser::with_security_config and
        // PriorityStream::set_security_config without either call consuming it.
        use crate::PjsParser;

        let security = SecurityConfig::new()
            .set_max_json_size(1024)
            .set_max_depth(10);

        let parser = PjsParser::with_security_config(&security);
        let mut stream = PriorityStream::new();
        stream.set_security_config(&security);

        assert!(parser.parse(r#"{"id": 1}"#).is_ok());
        assert!(stream.start(r#"{"id": 1}"#).is_ok());
    }

    #[wasm_bindgen_test]
    fn test_priority_config_builder_shared_between_parser_and_stream() {
        // Regression test for #404 (same by-value hazard, different type): a
        // single PriorityConfigBuilder instance must be usable by both
        // PjsParser::with_config and PriorityStream::with_config without
        // either call consuming it.
        use crate::PjsParser;

        let config = PriorityConfigBuilder::new().add_critical_field("id".to_string());

        let parser = PjsParser::with_config(&config);
        let stream = PriorityStream::with_config(&config);

        assert!(parser.parse(r#"{"id": 1}"#).is_ok());
        assert!(stream.start(r#"{"id": 1}"#).is_ok());
    }

    #[wasm_bindgen_test]
    fn test_stream_start_array_too_large_emits_error() {
        use std::cell::RefCell;
        use std::rc::Rc;
        use wasm_bindgen::closure::Closure;

        let security = SecurityConfig::new().set_max_array_elements(2);
        let mut stream = PriorityStream::new();
        stream.set_security_config(&security);

        let received: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let received_clone = received.clone();
        let callback = Closure::wrap(Box::new(move |err: JsValue| {
            *received_clone.borrow_mut() = err.as_string();
        }) as Box<dyn FnMut(JsValue)>);
        stream.on_error(
            callback
                .as_ref()
                .unchecked_ref::<js_sys::Function>()
                .clone(),
        );
        callback.forget();

        let result = stream.start(r#"{"items": [1, 2, 3]}"#);

        assert!(result.is_err());
        assert!(
            received
                .borrow()
                .as_deref()
                .unwrap_or_default()
                .contains("Array too large"),
            "Expected onError to fire with array size message, got: {:?}",
            received.borrow()
        );
    }

    type ThrowingCallback =
        wasm_bindgen::closure::Closure<dyn FnMut(JsValue) -> Result<(), JsValue>>;

    /// A callback that counts its calls in `calls` and throws `"boom"`.
    fn throwing(calls: &std::rc::Rc<std::cell::Cell<u32>>) -> ThrowingCallback {
        let calls = calls.clone();
        ThrowingCallback::new(move |_| {
            calls.set(calls.get() + 1);
            Err(JsValue::from_str("boom"))
        })
    }

    fn function_of(callback: &ThrowingCallback) -> js_sys::Function {
        callback
            .as_ref()
            .unchecked_ref::<js_sys::Function>()
            .clone()
    }

    #[wasm_bindgen_test]
    fn test_throwing_on_frame_stops_delivery() {
        let frames = std::rc::Rc::default();
        let others = std::rc::Rc::default();
        let on_frame = throwing(&frames);
        let other = throwing(&others);
        let mut stream = PriorityStream::new();
        stream.on_frame(function_of(&on_frame));
        stream.on_complete(function_of(&other));
        stream.on_error(function_of(&other));

        let thrown = stream.start(r#"{"id": 1, "bio": "x"}"#).unwrap_err();

        assert_eq!(thrown.as_string().as_deref(), Some("boom"));
        assert_eq!((frames.get(), others.get()), (1, 0));
    }

    #[wasm_bindgen_test]
    fn test_throwing_on_complete_and_on_error_propagate() {
        let calls = std::rc::Rc::default();
        let callback = throwing(&calls);
        let mut stream = PriorityStream::new();
        stream.on_complete(function_of(&callback));
        stream.on_error(function_of(&callback));

        for input in [r#"{"id": 1}"#, r#"{"invalid"#] {
            let thrown = stream.start(input).unwrap_err();
            assert_eq!(thrown.as_string().as_deref(), Some("boom"));
        }
        assert_eq!(calls.get(), 2);
    }

    #[wasm_bindgen_test]
    fn test_frame_data_payload_not_empty() {
        let stream_id = StreamId::new();
        let mut obj = std::collections::HashMap::new();
        obj.insert("test".to_string(), JsonData::String("value".to_string()));
        let data = JsonData::Object(obj);
        let frame = Frame::skeleton(stream_id, 0, data);

        let frame_data = FrameData::from(&frame);
        assert!(!frame_data.payload.is_empty());
    }
}
