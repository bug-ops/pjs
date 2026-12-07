//! Priority assignment for the WebAssembly bindings.
//!
//! This module is a thin adapter on top of
//! [`pjson_rs_domain::services::compute_priority`]. It exists so the
//! WebAssembly transport produces the same priorities as the HTTP transport
//! for the same payload — see issue #242 for the divergence this resolves.
//!
//! The JS-facing customisation surface is
//! [`crate::priority_config::PriorityConfigBuilder`], which builds a
//! [`PriorityHeuristicConfig`] directly; the actual algorithm lives entirely
//! in the domain crate.

use pjson_rs_domain::services::{PriorityHeuristicConfig, ValueShape, compute_priority};
use pjson_rs_domain::value_objects::{JsonData, JsonPath, Priority};

/// Priority assignment engine for JSON data.
///
/// Holds the [`PriorityHeuristicConfig`] it is built with; the configuration
/// is immutable afterwards.
#[derive(Debug)]
pub struct PriorityAssigner {
    heuristic: PriorityHeuristicConfig,
}

impl PriorityAssigner {
    /// Create a priority assigner with the default configuration.
    pub fn new() -> Self {
        Self::with_config(PriorityHeuristicConfig::default())
    }

    /// Create a priority assigner with a custom configuration.
    pub fn with_config(heuristic: PriorityHeuristicConfig) -> Self {
        Self { heuristic }
    }

    /// Calculate priority for a single `(path, value)` pair.
    ///
    /// Delegates entirely to
    /// [`pjson_rs_domain::services::compute_priority`] and allocates nothing.
    pub fn calculate_field_priority(&self, path: &JsonPath, value: &JsonData) -> Priority {
        compute_priority(&self.heuristic, path, ValueShape::from(value))
    }

    /// The heuristic to plan a whole document with.
    pub(crate) fn heuristic(&self) -> &PriorityHeuristicConfig {
        &self.heuristic
    }
}

impl Default for PriorityAssigner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn default_config_creation() {
        let config = PriorityHeuristicConfig::default();
        assert!(config.critical_fields.iter().any(|i| i == "id"));
        assert!(config.high_fields.iter().any(|i| i == "name"));
        assert_eq!(config.large_array_threshold, 100);
    }

    #[test]
    fn field_priority_calculation_matches_domain() {
        let assigner = PriorityAssigner::new();

        let path = JsonPath::new("$.id").expect("valid path");
        let value = JsonData::Integer(123);
        assert_eq!(
            assigner.calculate_field_priority(&path, &value),
            Priority::CRITICAL
        );

        let path = JsonPath::new("$.name").expect("valid path");
        let value = JsonData::String("John".to_string());
        assert_eq!(
            assigner.calculate_field_priority(&path, &value),
            Priority::HIGH
        );

        let path = JsonPath::new("$.reviews").expect("valid path");
        let value = JsonData::Array(vec![]);
        assert_eq!(
            assigner.calculate_field_priority(&path, &value),
            Priority::BACKGROUND
        );
    }

    #[test]
    fn depth_based_priority_uses_domain_fallback() {
        let assigner = PriorityAssigner::new();

        let path = JsonPath::new("$.field").expect("valid path");
        let value = JsonData::String("value".to_string());
        let priority = assigner.calculate_field_priority(&path, &value);
        // depth-1 + short-string = MEDIUM (50) + 20 + 5 = 75 > MEDIUM (50)
        assert!(priority > Priority::MEDIUM);

        let path = JsonPath::new("$.a.b.c.d").expect("valid path");
        let value = JsonData::String("value".to_string());
        let priority = assigner.calculate_field_priority(&path, &value);
        // depth 4 → no boost; short-string → +5 → 55 (still ≥ MEDIUM).
        assert!(priority >= Priority::MEDIUM);

        // Truly deep field (depth > 5) loses 10 points.
        let path = JsonPath::new("$.a.b.c.d.e.f").expect("valid path");
        let value = JsonData::Object(HashMap::new());
        let priority = assigner.calculate_field_priority(&path, &value);
        assert!(priority < Priority::MEDIUM);
    }
}
