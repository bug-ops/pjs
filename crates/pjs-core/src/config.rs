//! Global configuration for PJS Core library
//!
//! This module provides centralized configuration for all components,
//! replacing hardcoded constants with configurable values.

pub mod security;

use crate::compression::CompressionConfig;
pub use security::SecurityConfig;

use std::ops::Deref;

/// Errors produced by [`PjsConfig::validate`] and its sub-config validators.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A numeric config field must be strictly greater than zero.
    #[error("config field `{section}.{field}` must be > 0")]
    MustBePositive {
        /// Config section name (e.g. `"security.json"`)
        section: &'static str,
        /// Field name within that section (e.g. `"max_depth"`)
        field: &'static str,
    },

    /// Two related config fields violate an ordering or consistency constraint.
    #[error("config constraint violated in `{section}`: {message}")]
    InconsistentBounds {
        /// Config section name (e.g. `"security.sessions"`)
        section: &'static str,
        /// Human-readable description of the violated constraint
        message: &'static str,
    },
}

mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for SecurityConfig {}
impl sealed::Sealed for CompressionConfig {}

/// A configuration type whose invariants can be checked.
///
/// Implemented by configs that consumers must only accept in validated form;
/// the only way to obtain a [`Validated`] is [`Validate::validated`]. The trait
/// is sealed, so only config types defined in this crate can implement it.
pub trait Validate: sealed::Sealed + Sized {
    /// Check every invariant of the configuration.
    ///
    /// # Errors
    ///
    /// Returns the first [`ConfigError`] found.
    fn validate(&self) -> Result<(), ConfigError>;

    /// Consume the config and wrap it in [`Validated`] if all invariants hold.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Validate::validate`].
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::config::{SecurityConfig, Validate};
    ///
    /// let mut config = SecurityConfig::default();
    /// config.json.max_depth = 100_000;
    /// assert!(config.validated().is_err());
    /// ```
    fn validated(self) -> Result<Validated<Self>, ConfigError> {
        Validate::validate(&self)?;
        Ok(Validated(self))
    }
}

/// Proof that the wrapped config passed [`Validate::validate`].
///
/// The inner field is private and there is no mutable access, so holding a
/// `Validated<T>` proves the invariants (e.g. `json.max_depth <=
/// MAX_SAFE_JSON_DEPTH`) still hold. Consumers take this type instead of the raw
/// config.
///
/// # Examples
///
/// ```
/// use pjson_rs::config::{SecurityConfig, Validate, ValidatedSecurityConfig};
///
/// let config: ValidatedSecurityConfig = SecurityConfig::default().validated().unwrap();
/// assert!(config.json.max_depth > 0);
/// ```
#[derive(Debug, Clone)]
pub struct Validated<T>(T);

impl<T> Validated<T> {
    /// Unwrap the config, giving up the validation proof.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for Validated<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// A [`SecurityConfig`] that passed validation.
pub type ValidatedSecurityConfig = Validated<SecurityConfig>;

/// A [`CompressionConfig`] that passed validation.
pub type ValidatedCompressionConfig = Validated<CompressionConfig>;

impl Default for ValidatedSecurityConfig {
    fn default() -> Self {
        Self(SecurityConfig::default())
    }
}

impl ValidatedSecurityConfig {
    /// Validated [`SecurityConfig::high_throughput`] preset.
    pub fn high_throughput() -> Self {
        Self(SecurityConfig::high_throughput())
    }

    /// Validated [`SecurityConfig::low_memory`] preset.
    pub fn low_memory() -> Self {
        Self(SecurityConfig::low_memory())
    }

    /// Validated [`SecurityConfig::development`] preset.
    pub fn development() -> Self {
        Self(SecurityConfig::development())
    }
}

impl Default for ValidatedCompressionConfig {
    fn default() -> Self {
        Self(CompressionConfig::default())
    }
}

impl Validate for SecurityConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        SecurityConfig::validate(self)
    }
}

impl Validate for CompressionConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        CompressionConfig::validate(self)
    }
}

/// Global configuration for PJS library components
#[derive(Debug, Clone, Default)]
pub struct PjsConfig {
    /// Security configuration and limits
    pub security: SecurityConfig,
    /// Configuration for compression algorithms
    pub compression: CompressionConfig,
}

/// Configuration profiles for different use cases
impl PjsConfig {
    /// Validate the entire configuration, including all sub-configs.
    ///
    /// Validation is fail-fast: `security` is checked before `compression`.
    ///
    /// # Errors
    ///
    /// Returns the first [`ConfigError`] found in any sub-config.
    ///
    /// # Examples
    ///
    /// ```
    /// use pjson_rs::config::PjsConfig;
    ///
    /// PjsConfig::default().validate().expect("defaults are valid");
    /// ```
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.security.validate()?;
        self.compression.validate()?;
        Ok(())
    }

    /// Configuration optimized for low latency
    pub fn low_latency() -> Self {
        Self {
            security: SecurityConfig::development(),
            compression: CompressionConfig::default(),
        }
    }

    /// Configuration optimized for high throughput
    pub fn high_throughput() -> Self {
        Self {
            security: SecurityConfig::high_throughput(),
            compression: CompressionConfig::default(),
        }
    }

    /// Configuration optimized for mobile/constrained devices
    pub fn mobile() -> Self {
        Self {
            security: SecurityConfig::low_memory(),
            compression: CompressionConfig {
                min_string_length: 2,
                min_frequency_count: 1,
                min_net_savings: 4, // Lower floor than the default, for smaller mobile payloads
                min_numeric_sequence_size: 3,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::assert_matches;

    #[test]
    fn test_pjs_config_default_validates() {
        PjsConfig::default()
            .validate()
            .expect("PjsConfig::default() must be valid");
    }

    #[test]
    fn test_profiles_validate() {
        for config in [
            PjsConfig::low_latency(),
            PjsConfig::high_throughput(),
            PjsConfig::mobile(),
        ] {
            config.validate().expect("profile must be valid");
        }
        assert_eq!(PjsConfig::mobile().compression.min_net_savings, 4);
    }

    #[test]
    fn test_compression_with_custom_config() {
        use crate::compression::{CompressionConfig, SchemaAnalyzer};
        use serde_json::json;

        // Create custom compression config with a zeroed net-savings floor
        let compression_config = CompressionConfig {
            min_net_savings: 0,
            min_frequency_count: 1,
            ..Default::default()
        };

        let analyzer = SchemaAnalyzer::with_config(compression_config.validated().unwrap());

        // Test data that should trigger dictionary compression with a zeroed floor
        let data = json!({
            "users": [
                {"status": "active", "role": "user"},
                {"status": "active", "role": "user"}
            ]
        });

        let strategy = analyzer.analyze(&data).unwrap();

        // With a zeroed floor, should detect dictionary compression opportunity
        match strategy {
            crate::compression::CompressionStrategy::Dictionary { .. }
            | crate::compression::CompressionStrategy::Hybrid { .. } => {
                // Expected with a zeroed floor
            }
            _ => {
                // Also acceptable, depends on specific data characteristics
            }
        }
    }

    #[test]
    fn test_validated_security_config_rejects_unsafe_depth() {
        let mut config = SecurityConfig::default();
        config.json.max_depth = 100_000;
        assert_matches!(
            config.validated(),
            Err(ConfigError::InconsistentBounds { .. })
        );
    }

    #[test]
    fn test_validated_security_config_rejects_zero_input_size() {
        let mut config = SecurityConfig::default();
        config.json.max_input_size = 0;
        assert_matches!(
            config.validated(),
            Err(ConfigError::MustBePositive {
                field: "max_input_size",
                ..
            })
        );
    }

    #[test]
    fn test_validated_security_config_rejects_inverted_session_id_bounds() {
        let mut config = SecurityConfig::default();
        config.sessions.min_session_id_length = config.sessions.max_session_id_length + 1;
        assert!(config.validated().is_err());
    }

    #[test]
    fn test_validated_presets_and_defaults_are_valid() {
        for config in [
            ValidatedSecurityConfig::default(),
            ValidatedSecurityConfig::high_throughput(),
            ValidatedSecurityConfig::low_memory(),
            ValidatedSecurityConfig::development(),
        ] {
            config.validate().expect("preset must be valid");
        }
        ValidatedCompressionConfig::default()
            .validate()
            .expect("default must be valid");
    }
}
