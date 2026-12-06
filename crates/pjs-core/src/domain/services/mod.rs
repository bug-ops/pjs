//! Domain services implementing complex business logic
//!
//! These services orchestrate domain entities and value objects
//! to implement complex business workflows using Clean Architecture principles.

pub mod validation_service;

pub use validation_service::ValidationService;
