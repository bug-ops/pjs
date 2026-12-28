//! Security configuration and limits

use crate::config::{ConfigError, ValidatedSecurityConfig};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Security configuration for the PJS system
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecurityConfig {
    /// JSON processing limits
    pub json: JsonLimits,

    /// Buffer management limits
    pub buffers: BufferLimits,
}

/// Hard ceiling on [`JsonLimits::max_depth`], enforced by [`SecurityConfig::validate`].
///
/// `sonic-rs` enforces its own recursion limit (about 200 levels in release builds),
/// so this ceiling bounds misconfiguration (e.g. an operator or deserialized config
/// setting an unreasonably large limit) and the recursion of PJS parsers; it does
/// not by itself guarantee safety on every stack size.
pub const MAX_SAFE_JSON_DEPTH: usize = 512;

const MAX_DEPTH_EXCEEDED: &str = "max_depth exceeds MAX_SAFE_JSON_DEPTH (excessive depth risks \
     stack exhaustion)";

/// A JSON nesting limit in `1..=`[`MAX_SAFE_JSON_DEPTH`].
///
/// Recursive consumers take this instead of a raw `usize`, so an unsafe limit
/// is unrepresentable.
///
/// # Examples
///
/// ```
/// use pjson_rs::config::security::{MAX_SAFE_JSON_DEPTH, MaxDepth};
///
/// assert!(MaxDepth::new(64).is_ok());
/// assert!(MaxDepth::new(0).is_err());
/// assert!(MaxDepth::new(MAX_SAFE_JSON_DEPTH + 1).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxDepth(usize);

impl MaxDepth {
    /// Create a depth limit.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::MustBePositive`] for zero and
    /// [`ConfigError::InconsistentBounds`] above [`MAX_SAFE_JSON_DEPTH`].
    pub fn new(depth: usize) -> Result<Self, ConfigError> {
        if depth == 0 {
            return Err(ConfigError::MustBePositive {
                section: "security.json",
                field: "max_depth",
            });
        }
        if depth > MAX_SAFE_JSON_DEPTH {
            return Err(ConfigError::InconsistentBounds {
                section: "security.json",
                message: MAX_DEPTH_EXCEEDED,
            });
        }
        Ok(Self(depth))
    }

    /// The limit as a plain number.
    pub fn get(self) -> usize {
        self.0
    }
}

impl Default for MaxDepth {
    fn default() -> Self {
        Self(JsonLimits::default().max_depth)
    }
}

impl From<&ValidatedSecurityConfig> for MaxDepth {
    fn from(config: &ValidatedSecurityConfig) -> Self {
        // A validated config guarantees `1..=MAX_SAFE_JSON_DEPTH`.
        Self(config.json.max_depth)
    }
}

/// JSON processing security limits
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonLimits {
    /// Maximum JSON input size in bytes
    pub max_input_size: usize,

    /// Maximum JSON nesting depth
    pub max_depth: usize,

    /// Maximum number of keys in a JSON object
    pub max_object_keys: usize,

    /// Maximum array length
    pub max_array_length: usize,

    /// Maximum string length in JSON
    pub max_string_length: usize,
}

/// Buffer management security limits
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BufferLimits {
    /// Maximum individual buffer size
    pub max_buffer_size: usize,

    /// Maximum total memory for all buffer pools
    pub max_total_memory: usize,

    /// Buffer time-to-live before cleanup
    pub buffer_ttl_secs: u64,

    /// Maximum buffers per size bucket
    pub max_buffers_per_bucket: usize,
}

impl Default for JsonLimits {
    fn default() -> Self {
        Self {
            max_input_size: 100 * 1024 * 1024, // 100MB
            max_depth: 64,
            max_object_keys: 10_000,
            max_array_length: 1_000_000,
            max_string_length: 10 * 1024 * 1024, // 10MB
        }
    }
}

impl Default for BufferLimits {
    fn default() -> Self {
        Self {
            max_buffer_size: 256 * 1024 * 1024,  // 256MB
            max_total_memory: 512 * 1024 * 1024, // 512MB
            buffer_ttl_secs: 300,                // 5 minutes
            max_buffers_per_bucket: 50,
        }
    }
}

impl SecurityConfig {
    /// Validate all security configuration values.
    ///
    /// Returns `Err` if any invariant is violated (e.g. `max_depth` exceeds
    /// [`MAX_SAFE_JSON_DEPTH`], or a size limit is zero).
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::MustBePositive`] when any limit, count or TTL is zero.
    /// Returns [`ConfigError::InconsistentBounds`] when `max_depth` exceeds
    /// [`MAX_SAFE_JSON_DEPTH`] or `buffers.max_buffer_size` exceeds
    /// `buffers.max_total_memory`.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::config::SecurityConfig;
    ///
    /// SecurityConfig::default().validate().expect("defaults are valid");
    /// ```
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.json.max_depth > MAX_SAFE_JSON_DEPTH {
            return Err(ConfigError::InconsistentBounds {
                section: "security.json",
                message: MAX_DEPTH_EXCEEDED,
            });
        }

        macro_rules! must_be_positive {
            ($section:expr, $field:expr, $value:expr) => {
                if $value == 0 {
                    return Err(ConfigError::MustBePositive {
                        section: $section,
                        field: $field,
                    });
                }
            };
        }

        must_be_positive!("security.json", "max_input_size", self.json.max_input_size);
        must_be_positive!("security.json", "max_depth", self.json.max_depth);
        must_be_positive!(
            "security.json",
            "max_string_length",
            self.json.max_string_length
        );
        must_be_positive!(
            "security.buffers",
            "max_buffer_size",
            self.buffers.max_buffer_size
        );
        must_be_positive!(
            "security.buffers",
            "max_total_memory",
            self.buffers.max_total_memory
        );
        must_be_positive!(
            "security.json",
            "max_object_keys",
            self.json.max_object_keys
        );
        must_be_positive!(
            "security.json",
            "max_array_length",
            self.json.max_array_length
        );
        must_be_positive!(
            "security.buffers",
            "buffer_ttl_secs",
            self.buffers.buffer_ttl_secs
        );
        must_be_positive!(
            "security.buffers",
            "max_buffers_per_bucket",
            self.buffers.max_buffers_per_bucket
        );

        if self.buffers.max_buffer_size > self.buffers.max_total_memory {
            return Err(ConfigError::InconsistentBounds {
                section: "security.buffers",
                message: "max_buffer_size must be <= max_total_memory",
            });
        }

        Ok(())
    }

    /// Create a configuration optimized for high-throughput scenarios
    pub fn high_throughput() -> Self {
        Self {
            json: JsonLimits {
                max_input_size: 500 * 1024 * 1024, // 500MB
                max_depth: 128,
                max_object_keys: 50_000,
                max_array_length: 5_000_000,
                max_string_length: 50 * 1024 * 1024, // 50MB
            },
            buffers: BufferLimits {
                max_buffer_size: 1024 * 1024 * 1024,      // 1GB
                max_total_memory: 2 * 1024 * 1024 * 1024, // 2GB
                buffer_ttl_secs: 600,                     // 10 minutes
                max_buffers_per_bucket: 200,
            },
        }
    }

    /// Create a configuration optimized for low-memory environments
    pub fn low_memory() -> Self {
        Self {
            json: JsonLimits {
                max_input_size: 10 * 1024 * 1024, // 10MB
                max_depth: 32,
                max_object_keys: 1_000,
                max_array_length: 100_000,
                max_string_length: 1024 * 1024, // 1MB
            },
            buffers: BufferLimits {
                max_buffer_size: 10 * 1024 * 1024,  // 10MB
                max_total_memory: 50 * 1024 * 1024, // 50MB
                buffer_ttl_secs: 60,                // 1 minute
                max_buffers_per_bucket: 10,
            },
        }
    }

    /// Create a configuration optimized for development/testing
    pub fn development() -> Self {
        Self {
            json: JsonLimits {
                max_input_size: 50 * 1024 * 1024, // 50MB
                max_depth: 64,
                max_object_keys: 5_000,
                max_array_length: 500_000,
                max_string_length: 5 * 1024 * 1024, // 5MB
            },
            buffers: BufferLimits {
                max_buffer_size: 100 * 1024 * 1024,  // 100MB
                max_total_memory: 200 * 1024 * 1024, // 200MB
                buffer_ttl_secs: 120,                // 2 minutes
                max_buffers_per_bucket: 25,
            },
        }
    }

    /// Get buffer TTL as Duration
    pub fn buffer_ttl(&self) -> Duration {
        Duration::from_secs(self.buffers.buffer_ttl_secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigError;
    use core::assert_matches;

    #[test]
    fn test_default_security_config() {
        let config = SecurityConfig::default();

        // Test reasonable defaults
        assert!(config.json.max_input_size > 0);
        assert!(config.buffers.max_buffer_size > 0);
    }

    #[test]
    fn test_security_config_default_validates() {
        SecurityConfig::default()
            .validate()
            .expect("SecurityConfig::default() must be valid");
    }

    #[test]
    fn test_config_with_removed_network_section_still_loads() {
        let mut value = serde_json::to_value(SecurityConfig::default()).unwrap();
        value["network"] = serde_json::json!({
            "connection_timeout_secs": 30,
            "max_http_payload_size": 1,
        });

        serde_json::from_value::<SecurityConfig>(value).expect("unknown section is ignored");
    }

    #[test]
    fn test_rejects_max_depth_above_hard_ceiling() {
        let mut config = SecurityConfig::default();
        config.json.max_depth = MAX_SAFE_JSON_DEPTH + 1;
        let err = config.validate().unwrap_err();
        assert_matches!(
            err,
            ConfigError::InconsistentBounds {
                section: "security.json",
                ..
            }
        );
    }

    #[test]
    fn test_max_depth_exactly_at_hard_ceiling_validates() {
        let mut config = SecurityConfig::default();
        config.json.max_depth = MAX_SAFE_JSON_DEPTH;
        config.validate().expect("boundary value must be valid");
    }

    #[test]
    fn test_max_deserialize_depth_matches_domain_guard_defaults() {
        // Message only claims the *default* coupling: `high_throughput()` (128)
        // and `low_memory()` (32) intentionally diverge from
        // `MAX_DESERIALIZE_DEPTH` and are not, and should not be, covered here.
        // If this fails, lower the higher value to match — do not raise the
        // lower one, since both bound stack depth per #464.
        let msg = "pjs-domain's MAX_DESERIALIZE_DEPTH (a hard ceiling enforced by \
                    JsonData's Deserialize impl) and pjs-core's JsonLimits::max_depth \
                    (a configurable knob enforced by SecurityValidator) should default \
                    to the same value, so a default JsonLimits does not admit input \
                    that JsonData::deserialize would then reject";

        assert_eq!(
            pjson_rs_domain::MAX_DESERIALIZE_DEPTH,
            SecurityConfig::default().json.max_depth,
            "{msg}"
        );
        assert_eq!(
            pjson_rs_domain::MAX_DESERIALIZE_DEPTH,
            SecurityConfig::development().json.max_depth,
            "{msg}"
        );
    }

    #[cfg(feature = "partial-parse")]
    #[test]
    fn test_jiter_config_default_max_depth_matches_domain_guard() {
        assert_eq!(
            pjson_rs_domain::MAX_DESERIALIZE_DEPTH,
            crate::parser::partial::JiterConfig::default()
                .max_depth
                .get(),
            "JiterPartialParser's default max_depth should match pjs-domain's \
             MAX_DESERIALIZE_DEPTH hard ceiling"
        );
    }

    #[test]
    fn test_high_throughput_config() {
        let config = SecurityConfig::high_throughput();
        let default = SecurityConfig::default();

        assert!(config.json.max_input_size > default.json.max_input_size);
        assert!(config.json.max_depth > default.json.max_depth);
        assert!(config.json.max_object_keys > default.json.max_object_keys);
        assert!(config.json.max_array_length > default.json.max_array_length);
        assert!(config.json.max_string_length > default.json.max_string_length);
        assert!(config.buffers.max_buffer_size > default.buffers.max_buffer_size);
        assert!(config.buffers.max_total_memory > default.buffers.max_total_memory);
        assert!(config.buffers.buffer_ttl_secs > default.buffers.buffer_ttl_secs);
        assert!(config.buffers.max_buffers_per_bucket > default.buffers.max_buffers_per_bucket);
    }

    #[test]
    fn test_low_memory_config() {
        let config = SecurityConfig::low_memory();
        let default = SecurityConfig::default();

        // Low memory should have lower limits
        assert!(config.json.max_input_size <= default.json.max_input_size);
        assert!(config.buffers.max_total_memory <= default.buffers.max_total_memory);
        assert!(config.buffers.max_buffers_per_bucket <= default.buffers.max_buffers_per_bucket);
    }

    #[test]
    fn test_duration_conversions() {
        let config = SecurityConfig::default();

        assert!(config.buffer_ttl().as_secs() > 0);
    }

    #[test]
    fn test_max_depth_rejects_unsafe_values() {
        assert!(MaxDepth::new(100_000).is_err());
        assert!(MaxDepth::new(MAX_SAFE_JSON_DEPTH + 1).is_err());
        assert!(MaxDepth::new(0).is_err());
        assert_eq!(
            MaxDepth::new(MAX_SAFE_JSON_DEPTH).unwrap().get(),
            MAX_SAFE_JSON_DEPTH
        );
    }

    #[test]
    fn test_presets_validate() {
        SecurityConfig::high_throughput().validate().unwrap();
        SecurityConfig::low_memory().validate().unwrap();
        SecurityConfig::development().validate().unwrap();
    }
}
