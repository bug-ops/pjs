//! Domain services
//!
//! Stateless domain logic that does not naturally belong to a single entity
//! or value object. Services here are pure and WASM-compatible.

pub mod patch_plan;
pub mod priority;
pub mod skeleton;

pub use patch_plan::{PatchPlan, plan_patches};
pub use priority::{
    PriorityHeuristicConfig, ValueShape, compute_priority, compute_root_member_priority,
};
pub use skeleton::{LeafKind, skeleton};
