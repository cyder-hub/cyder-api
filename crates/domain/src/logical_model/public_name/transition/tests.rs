use super::*;
use crate::{
    channel::ApiRequestContractId,
    logical_model::{
        LogicalPublicNameDiagnostic, LogicalPublicNameDiagnosticKey,
        LogicalPublicNameDiagnosticKind, LogicalPublicNameDiagnosticReason, LogicalPublicNameEntry,
        LogicalPublicNameFamily, LogicalPublicNameProvenance, LogicalPublicNameProvenanceKind,
    },
};
fn entry(public_name: &str, suffix: Option<&str>) -> LogicalPublicNameEntry {
    LogicalPublicNameEntry {
        public_name: public_name.to_string(),
        logical_model_id: 10,
        base_name: "chat".to_string(),
        suffix: suffix.map(str::to_string),
        provenance: suffix
            .map(|_| {
                vec![LogicalPublicNameProvenance {
                    provider_id: 100,
                    request_contract: ApiRequestContractId::ChatCompletions,
                    variant_id: 1000,
                    kind: LogicalPublicNameProvenanceKind::ProviderSuffix,
                }]
            })
            .unwrap_or_default(),
    }
}

fn registry(entries: Vec<LogicalPublicNameEntry>) -> LogicalPublicNameRegistry {
    LogicalPublicNameRegistry {
        families: vec![LogicalPublicNameFamily {
            logical_model_id: 10,
            base_name: "chat".to_string(),
            provider_id: Some(100),
            declared_request_contracts: vec![ApiRequestContractId::ChatCompletions],
            entries: entries.clone(),
        }],
        entries,
        diagnostics: Vec::new(),
    }
}

fn diagnostic(
    public_name: &str,
    logical_model_id: i64,
    provider_id: i64,
    variant_id: i64,
) -> LogicalPublicNameDiagnostic {
    LogicalPublicNameDiagnostic {
        key: LogicalPublicNameDiagnosticKey {
            kind: LogicalPublicNameDiagnosticKind::PublicNameConflict,
            public_name: Some(public_name.to_string()),
            logical_model_ids: vec![logical_model_id],
            suffixes: Vec::new(),
            provider_ids: vec![provider_id],
            variant_ids: vec![variant_id],
        },
        reason: LogicalPublicNameDiagnosticReason::Conflict,
    }
}
fn scope() -> RegistryMutationScope {
    RegistryMutationScope::try_new(vec![10], vec![100], vec![1000]).unwrap()
}

#[test]
fn registry_repair_rejects_new_replaced_and_unrelated_diagnostics() {
    let valid = registry(vec![entry("chat", None)]);
    let mut invalid = valid.clone();
    invalid.diagnostics.push(diagnostic("chat", 10, 100, 1000));
    assert_eq!(
        validate_registry_transition(&scope(), &valid, &invalid),
        Err(RegistryTransitionError::DiagnosticSetExpanded)
    );
    let mut replaced = invalid.clone();
    replaced.diagnostics = vec![diagnostic("other", 11, 101, 1001)];
    assert_eq!(
        validate_registry_transition(&scope(), &invalid, &replaced),
        Err(RegistryTransitionError::DiagnosticSetExpanded)
    );
    let mut before = invalid.clone();
    before.diagnostics.push(diagnostic("other", 11, 101, 1001));
    let mut after = invalid.clone();
    after.families[0]
        .entries
        .push(entry("chat-fast", Some("fast")));
    after.entries = after.families[0].entries.clone();
    assert_eq!(
        validate_registry_transition(&scope(), &before, &after),
        Err(RegistryTransitionError::UnrelatedDiagnosticRepair)
    );
}

#[test]
fn registry_repair_accepts_strict_related_reduction_and_unchanged_families() {
    let unrelated = diagnostic("other", 11, 101, 1001);
    let mut before = registry(vec![entry("chat", None)]);
    before.diagnostics = vec![diagnostic("chat", 10, 100, 1000), unrelated.clone()];
    let mut after = registry(vec![entry("chat", None), entry("chat-fast", Some("fast"))]);
    after.diagnostics = vec![unrelated];
    assert!(validate_registry_transition(&scope(), &before, &after).is_ok());
    assert!(validate_registry_transition(&scope(), &before, &before).is_ok());
    let mut unchanged_diagnostics = after.clone();
    unchanged_diagnostics.diagnostics = before.diagnostics.clone();
    assert_eq!(
        validate_registry_transition(&scope(), &before, &unchanged_diagnostics),
        Err(RegistryTransitionError::DiagnosticSetNotReduced)
    );
}

#[test]
fn registry_scope_checks_logical_provider_and_variant_ownership_independently() {
    let mut before = registry(vec![entry("chat", None)]);
    before.diagnostics = vec![diagnostic("chat", 10, 100, 1000)];
    let after = registry(vec![entry("chat", None), entry("chat-fast", Some("fast"))]);
    for scope in [
        RegistryMutationScope::try_new(vec![10], vec![], vec![]).unwrap(),
        RegistryMutationScope::try_new(vec![], vec![100], vec![]).unwrap(),
        RegistryMutationScope::try_new(vec![], vec![], vec![1000]).unwrap(),
    ] {
        assert!(validate_registry_transition(&scope, &before, &after).is_ok());
    }
    let unrelated = RegistryMutationScope::try_new(vec![11], vec![101], vec![1001]).unwrap();
    assert_eq!(
        validate_registry_transition(&unrelated, &before, &after),
        Err(RegistryTransitionError::UnrelatedDiagnosticRepair)
    );
}

#[test]
fn registry_scope_requires_positive_unique_ids_and_keeps_stable_order() {
    assert!(RegistryMutationScope::try_new(vec![0], vec![], vec![]).is_err());
    assert!(RegistryMutationScope::try_new(vec![], vec![-1], vec![]).is_err());
    assert!(RegistryMutationScope::try_new(vec![], vec![], vec![1, 1]).is_err());
    assert_eq!(
        RegistryMutationScope::try_new(vec![3, 1], vec![i64::MAX], vec![]).unwrap(),
        RegistryMutationScope::try_new(vec![1, 3], vec![i64::MAX], vec![]).unwrap()
    );
}
