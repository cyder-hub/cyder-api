//! Model identity, operation capability, and Source binding contracts.

mod binding;
mod capability;
mod entity;
mod versioned;

pub use binding::{
    EXPLICIT_MODE, INHERIT_ALL_MODE, ModelSourceBinding, ModelSourceBindingInput,
    ModelSourceBindingValidationError, ModelSourceConfig, SourceBindingCandidate,
    validate_binding_sources, validate_source_config,
};
pub use capability::{
    ModelOperationCapabilityError, required_model_kind, validate_model_operation,
};
pub use entity::{Model, ModelSummaryItem};
pub use versioned::*;
