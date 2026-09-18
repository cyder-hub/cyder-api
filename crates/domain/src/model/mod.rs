//! Model identity and fixed operation capability contracts.

mod capability;
mod entity;
mod versioned;

pub use capability::{
    ModelOperationCapabilityError, required_model_kind, validate_model_operation,
};
pub use entity::{Model, ModelSummaryItem};
pub use versioned::*;
