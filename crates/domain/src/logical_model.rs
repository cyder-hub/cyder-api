//! Capability-owned single-target Logical Model and public-name contracts.

use thiserror::Error;

pub mod availability;
pub mod capability;
pub mod public_name;
pub mod requested_identity;

pub use availability::*;
pub use capability::*;
pub use public_name::*;
pub use requested_identity::*;

pub const MAX_LOGICAL_MODEL_NAME_BYTES: usize = 128;
pub const MAX_LOGICAL_MODEL_DESCRIPTION_CHARS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum LogicalModelValueError {
    #[error("logical model public name is invalid")]
    InvalidName,
    #[error("logical model description is invalid")]
    InvalidDescription,
}

pub fn normalize_logical_model_name(
    value: impl Into<String>,
) -> Result<String, LogicalModelValueError> {
    let normalized = value.into().trim().to_string();
    public_name::validate_logical_name_with_limit(&normalized, MAX_LOGICAL_MODEL_NAME_BYTES)
        .map_err(|_| LogicalModelValueError::InvalidName)?;
    Ok(normalized)
}

pub fn normalize_logical_model_description(
    value: Option<String>,
) -> Result<Option<String>, LogicalModelValueError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let normalized = value.trim().to_string();
    if normalized.is_empty() {
        return Ok(None);
    }
    if normalized.chars().count() > MAX_LOGICAL_MODEL_DESCRIPTION_CHARS
        || normalized.chars().any(char::is_control)
    {
        return Err(LogicalModelValueError::InvalidDescription);
    }
    Ok(Some(normalized))
}
