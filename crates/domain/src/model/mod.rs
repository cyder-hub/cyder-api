//! Capability-owned physical Model contracts.

use std::collections::BTreeMap;

use thiserror::Error;

mod accounting;
#[cfg(any(test, feature = "test-support"))]
pub mod accounting_historical;
mod contracts;
mod planner;

pub use accounting::*;
pub use contracts::*;
pub use planner::*;

pub const MAX_PHYSICAL_MODEL_NAME_CHARS: usize = 255;
pub const MAX_UPSTREAM_MODEL_NAME_CHARS: usize = 1024;
pub const MAX_CURRENT_PUBLIC_NAME_CHARS: usize =
    MAX_PHYSICAL_MODEL_NAME_CHARS + 1 + crate::request_patch::MAX_REQUEST_PATCH_SUFFIX_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ModelValueError {
    #[error("model name is invalid")]
    InvalidName,
}

pub fn normalize_initial_upstream_name(
    public_name: &str,
    upstream_name: Option<&str>,
) -> Result<String, ModelValueError> {
    validate_model_name(public_name, MAX_PHYSICAL_MODEL_NAME_CHARS)?;
    let candidate = upstream_name.unwrap_or(public_name).trim().to_string();
    validate_model_name(&candidate, MAX_UPSTREAM_MODEL_NAME_CHARS)?;
    Ok(candidate)
}

fn validate_model_name(value: &str, max_chars: usize) -> Result<(), ModelValueError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > max_chars
        || value.chars().any(char::is_control)
    {
        Err(ModelValueError::InvalidName)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CurrentPublicNameOwnerKind {
    LogicalModel,
    PatchVariant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentPublicNameClaim {
    pub public_name: String,
    pub owner_kind: CurrentPublicNameOwnerKind,
    pub owner_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("current public name {public_name:?} is claimed by multiple live resources")]
pub struct CurrentPublicNameConflict {
    pub public_name: String,
    pub owners: Vec<(CurrentPublicNameOwnerKind, i64)>,
}

pub fn build_current_public_name_directory(
    claims: impl IntoIterator<Item = CurrentPublicNameClaim>,
) -> Result<BTreeMap<String, CurrentPublicNameClaim>, CurrentPublicNameConflict> {
    let mut directory = BTreeMap::<String, CurrentPublicNameClaim>::new();
    for claim in claims {
        validate_model_name(&claim.public_name, MAX_CURRENT_PUBLIC_NAME_CHARS).map_err(|_| {
            CurrentPublicNameConflict {
                public_name: claim.public_name.clone(),
                owners: vec![(claim.owner_kind, claim.owner_id)],
            }
        })?;
        if let Some(existing) = directory.get(&claim.public_name) {
            return Err(CurrentPublicNameConflict {
                public_name: claim.public_name,
                owners: vec![
                    (existing.owner_kind, existing.owner_id),
                    (claim.owner_kind, claim.owner_id),
                ],
            });
        }
        directory.insert(claim.public_name.clone(), claim);
    }
    Ok(directory)
}
