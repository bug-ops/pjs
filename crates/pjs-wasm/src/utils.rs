//! Utility functions for WASM environment.
//!
//! This module provides helper functions for working with WebAssembly,
//! including panic hooks and browser console integration.

use serde::Serialize;
use wasm_bindgen::prelude::*;

/// Converts `value` into the JavaScript value `JSON.parse` yields for its JSON text.
///
/// Objects become plain objects and integers beyond 2^53 the nearest double.
///
/// # Errors
///
/// Returns an error if `value` cannot be written as JSON.
pub(crate) fn to_js<T: Serialize>(value: &T) -> Result<JsValue, JsValue> {
    let text = serde_json::to_string(value)
        .map_err(|e| JsValue::from_str(&format!("Serialization error: {e}")))?;
    js_sys::JSON::parse(&text)
}

/// Set panic hook for better error messages in browser.
///
/// When a panic occurs in WASM code, the default behavior is to show
/// a cryptic error message. This function installs a custom panic hook
/// that provides much more detailed error messages in the browser console.
///
/// This function is called automatically during module initialization.
pub fn set_panic_hook() {
    #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();
}

/// Log a message to the browser console.
///
/// This is a direct binding to JavaScript's `console.log` function.
///
/// # Arguments
///
/// * `s` - The string to log
///
/// # Example
///
/// ```rust,ignore
/// use crate::utils::log;
/// log("Hello from WASM!");
/// ```
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    pub fn log(s: &str);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_set_panic_hook() {
        // Should not panic
        set_panic_hook();
    }
}
