//! Boundary acceptance tests for the cross-field rules of `SecurityConfig::validate` (#614):
//! equal values are valid, only a strictly larger value is rejected.

use pjson_rs::SecurityConfig;

#[test]
fn test_validate_buffer_equal_to_total_memory_accepted() {
    let mut config = SecurityConfig::default();
    config.buffers.max_buffer_size = config.buffers.max_total_memory;
    assert!(config.validate().is_ok());
}
