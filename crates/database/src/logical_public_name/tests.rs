use super::*;
use cyder_domain::logical_model::{
    LogicalPublicNameDiagnosticKind as Kind, RegistryTransitionError,
};

fn projection() -> LogicalPublicNameDatabaseSnapshot {
    build_snapshot(
        vec![(1, None), (6, None)],
        vec![(2, "chat".into(), 10, None)],
        vec![(10, 1, None)],
        vec![(
            1000,
            1,
            "CHAT_COMPLETIONS".into(),
            None,
            Some("fast".into()),
            false,
            None,
        )],
    )
    .unwrap()
}

#[test]
fn native_projection_retains_global_owners_and_disabled_reservations() {
    let saved = projection();
    assert_eq!(saved.state.providers.len(), 2);
    assert!(saved.state.providers.iter().any(|p| p.provider_id == 6));
    assert!(saved.registry.is_trusted());
    assert!(saved.registry.find_trusted("chat-fast").unwrap().is_some());
    assert_eq!(saved.state.patch_variants[0].variant_id, 1000);
}

#[test]
fn native_projection_retains_deleted_logical_provider_state_but_removes_deleted_target_and_patch() {
    let saved = build_snapshot(
        vec![(1, Some(1))],
        vec![(2, "chat".into(), 10, Some(1))],
        vec![(10, 1, Some(1))],
        vec![(
            1000,
            1,
            "CHAT_COMPLETIONS".into(),
            None,
            Some("fast".into()),
            true,
            Some(1),
        )],
    )
    .unwrap();
    assert!(saved.state.providers[0].deleted);
    assert!(saved.state.logical_models[0].deleted);
    assert!(saved.state.target_models.is_empty());
    assert!(saved.state.patch_variants.is_empty());
    assert!(saved.registry.entries.is_empty());
}

#[test]
fn native_projection_closed_contract_error_never_echoes_raw_value() {
    for contract in [
        "GEMINI_COUNT_TOKENS",
        "OPENAI_EMBEDDINGS",
        "unknown-sensitive-marker",
    ] {
        let error = build_snapshot(
            vec![(1, None)],
            vec![],
            vec![],
            vec![(1000, 1, contract.into(), None, None, false, None)],
        )
        .unwrap_err();
        assert!(!error.to_string().contains(contract));
        assert!(matches!(
            error,
            LogicalPublicNameRepositoryError::Persistence(_)
        ));
    }
}

#[test]
fn native_projection_reports_missing_owners_invalid_suffix_and_foreign_scope() {
    let missing = build_snapshot(
        vec![(1, None)],
        vec![(2, "chat".into(), 10, None)],
        vec![(10, 1, Some(1))],
        vec![],
    )
    .unwrap();
    assert!(
        missing
            .registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == Kind::MissingTargetModel)
    );
    let missing = build_snapshot(
        vec![(1, Some(1))],
        vec![(2, "chat".into(), 10, None)],
        vec![(10, 1, None)],
        vec![],
    )
    .unwrap();
    assert!(
        missing
            .registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == Kind::MissingProvider)
    );
    let bad = build_snapshot(
        vec![(1, None)],
        vec![(2, "chat".into(), 10, None)],
        vec![(10, 1, None)],
        vec![(
            1000,
            1,
            "CHAT_COMPLETIONS".into(),
            None,
            Some("bad_suffix".into()),
            true,
            None,
        )],
    )
    .unwrap();
    assert!(
        bad.registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == Kind::InvalidSuffix)
    );
    let bad = build_snapshot(
        vec![(1, None), (6, None)],
        vec![(2, "chat".into(), 10, None)],
        vec![(10, 1, None)],
        vec![(
            1000,
            6,
            "CHAT_COMPLETIONS".into(),
            Some(10),
            Some("fast".into()),
            true,
            None,
        )],
    )
    .unwrap();
    assert!(
        bad.registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == Kind::InvalidPatchScope)
    );
}

fn collision(second: &str) -> LogicalPublicNameDatabaseSnapshot {
    build_snapshot(
        vec![(1, None)],
        vec![
            (1, "chat".into(), 10, None),
            (2, second.into(), 10, None),
            (3, "other".into(), 10, None),
        ],
        vec![(10, 1, None)],
        vec![(
            1000,
            1,
            "CHAT_COMPLETIONS".into(),
            None,
            Some("fast".into()),
            true,
            None,
        )],
    )
    .unwrap()
}
#[test]
fn native_commit_guard_retains_related_repair_and_rejects_diagnostic_replacement() {
    let before = collision("chat-fast");
    let after = collision("fixed");
    assert!(
        before
            .registry
            .diagnostics
            .iter()
            .any(|d| d.key.kind == Kind::PublicNameConflict)
    );
    let scope = RegistryMutationScope::try_new(vec![2], vec![1], vec![1000]).unwrap();
    validate_final_state(&scope, &before, &after).unwrap();
    let unrelated = RegistryMutationScope::try_new(vec![999], vec![999], vec![999]).unwrap();
    assert!(matches!(
        validate_final_state(&unrelated, &before, &after),
        Err(LogicalPublicNameRepositoryError::RegistryTransition {
            source: RegistryTransitionError::UnrelatedDiagnosticRepair,
            ..
        })
    ));
    assert!(matches!(
        validate_final_state(&scope, &before, &collision("other-fast")),
        Err(LogicalPublicNameRepositoryError::RegistryTransition {
            source: RegistryTransitionError::DiagnosticSetExpanded,
            ..
        })
    ));
    assert!(matches!(
        validate_projected_final_state(&scope, &before, &before.registry, &after),
        Err(LogicalPublicNameRepositoryError::ProjectedStateMismatch)
    ));
}
