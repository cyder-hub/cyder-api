//! Commit-time Registry protection, independent of management previews.
use super::{LogicalPublicNameDiagnosticKey, LogicalPublicNameRegistry};
use std::collections::BTreeSet;

/// Actual identities affected by the transaction, including its direct root.
/// This is an internal validation input, with no serialization or browser ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryMutationScope {
    logical_model_ids: Vec<i64>,
    provider_ids: Vec<i64>,
    variant_ids: Vec<i64>,
}
impl RegistryMutationScope {
    pub fn try_new(
        mut logical_model_ids: Vec<i64>,
        mut provider_ids: Vec<i64>,
        mut variant_ids: Vec<i64>,
    ) -> Result<Self, RegistryTransitionError> {
        for ids in [&mut logical_model_ids, &mut provider_ids, &mut variant_ids] {
            ids.sort_unstable();
            if ids.iter().any(|id| *id <= 0) || ids.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(RegistryTransitionError::InvalidScope);
            }
        }
        Ok(Self {
            logical_model_ids,
            provider_ids,
            variant_ids,
        })
    }
    fn relates_to(&self, key: &LogicalPublicNameDiagnosticKey) -> bool {
        self.logical_model_ids
            .iter()
            .any(|id| key.logical_model_ids.contains(id))
            || self
                .provider_ids
                .iter()
                .any(|id| key.provider_ids.contains(id))
            || self
                .variant_ids
                .iter()
                .any(|id| key.variant_ids.contains(id))
    }
}

pub fn validate_registry_transition(
    scope: &RegistryMutationScope,
    before: &LogicalPublicNameRegistry,
    after: &LogicalPublicNameRegistry,
) -> Result<(), RegistryTransitionError> {
    let before_keys: BTreeSet<_> = before
        .diagnostics
        .iter()
        .map(|diagnostic| &diagnostic.key)
        .collect();
    let after_keys: BTreeSet<_> = after
        .diagnostics
        .iter()
        .map(|diagnostic| &diagnostic.key)
        .collect();
    if !after_keys.is_subset(&before_keys) {
        return Err(RegistryTransitionError::DiagnosticSetExpanded);
    }
    if !before_keys.is_empty() && before.families != after.families {
        if after_keys.len() >= before_keys.len() {
            return Err(RegistryTransitionError::DiagnosticSetNotReduced);
        }
        if !before_keys
            .difference(&after_keys)
            .any(|key| scope.relates_to(key))
        {
            return Err(RegistryTransitionError::UnrelatedDiagnosticRepair);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryTransitionError {
    #[error("Registry mutation scope contains a non-positive or duplicate identity")]
    InvalidScope,
    #[error("public-name Registry transition introduces or replaces diagnostics")]
    DiagnosticSetExpanded,
    #[error("a family-changing repair must strictly reduce diagnostics")]
    DiagnosticSetNotReduced,
    #[error("a family-changing repair must remove a diagnostic related to its mutation scope")]
    UnrelatedDiagnosticRepair,
}

#[cfg(test)]
mod tests;
