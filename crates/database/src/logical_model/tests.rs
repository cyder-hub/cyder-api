use super::*;
use crate::TestDatabase;

const POSTGRES_URL_ENV: &str = "CYDER_R51_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r51_migration_test";
const POSTGRES_USER: &str = "cyder_r51_test";

async fn seed_targets(database: &TestDatabase) {
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, deleted_at, created_at, updated_at
             ) VALUES
                (10, 'disabled-provider', 'Disabled Provider', 'QUEUE', FALSE, NULL, 1, 1),
                (11, 'deleted-provider', 'Deleted Provider', 'QUEUE', TRUE, 2, 1, 2);
             INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled, deleted_at,
                created_at, updated_at
             ) VALUES
                (20, 10, 'physical-chat', 'upstream-chat', 'CHAT',
                 'INHERIT_ALL', 'METERED', FALSE, NULL, 1, 1),
                (21, 10, 'physical-embedding', NULL, 'EMBEDDING',
                 'INHERIT_ALL', 'FREE', TRUE, NULL, 1, 1),
                (22, 10, 'deleted-model', NULL, 'CHAT',
                 'INHERIT_ALL', 'METERED', TRUE, 2, 1, 2),
                (23, 11, 'orphaned-model', NULL, 'CHAT',
                 'INHERIT_ALL', 'METERED', TRUE, NULL, 1, 1);
             INSERT INTO upstream_source (
                id, provider_id, profile_type, reported_cost_profile, base_url, use_proxy,
                chat_completions_enabled, embeddings_enabled, rerank_enabled,
                is_enabled, is_default, created_at, updated_at
             ) VALUES (
                100, 10, 'OPENAI_COMPATIBLE', 'NONE', 'https://logical.example/v1', FALSE,
                TRUE, FALSE, FALSE, TRUE, TRUE, 1, 1
             );
             INSERT INTO request_patch_variant (
                id, source_id, model_id, suffix, enabled, expose_in_models,
                deleted_at, created_at, updated_at
             ) VALUES (1000, 100, NULL, 'fast', TRUE, TRUE, NULL, 1, 1);",
        )
        .await;
}

fn create_input(name: &str, target_model_id: i64, is_enabled: bool) -> CreateLogicalModelInput {
    CreateLogicalModelInput {
        name: name.to_string(),
        description: None,
        target_model_id,
        is_enabled,
    }
}

async fn exercise_repository_contract(database: &TestDatabase) {
    seed_targets(database).await;
    for target_model_id in [999, 22, 23] {
        assert!(matches!(
            LogicalModelRepository::create_at(
                database.runtime().as_ref(),
                create_input("missing-target", target_model_id, true),
                1_000,
            )
            .await,
            Err(LogicalModelRepositoryError::TargetNotFound {
                target_model_id: actual
            }) if actual == target_model_id
        ));
    }

    let zeta = LogicalModelRepository::create_at(
        database.runtime().as_ref(),
        CreateLogicalModelInput {
            name: "  Zeta  ".to_string(),
            description: Some("  operator alias  ".to_string()),
            target_model_id: 20,
            is_enabled: true,
        },
        1_000,
    )
    .await
    .expect("disabled Provider/Model and absent Source must not block create");
    assert!(zeta.changed);
    assert_eq!(zeta.detail.logical_model.name, "Zeta");
    assert_eq!(
        zeta.detail.logical_model.description.as_deref(),
        Some("operator alias")
    );
    assert_eq!(zeta.detail.logical_model.model_kind, ModelKind::Chat);
    assert_eq!(zeta.detail.logical_model.revision, 0);
    assert!(!zeta.detail.target.is_enabled);
    assert!(!zeta.detail.target.provider.is_enabled);

    let alpha = LogicalModelRepository::create_at(
        database.runtime().as_ref(),
        create_input("Alpha", 21, false),
        1_001,
    )
    .await
    .unwrap();
    let lower_alpha = LogicalModelRepository::create_at(
        database.runtime().as_ref(),
        create_input("alpha", 20, true),
        1_002,
    )
    .await
    .unwrap();
    assert_ne!(
        alpha.detail.logical_model.id,
        lower_alpha.detail.logical_model.id
    );
    assert!(matches!(
        LogicalModelRepository::create_at(
            database.runtime().as_ref(),
            create_input("Zeta", 21, false),
            1_003,
        )
        .await,
        Err(LogicalModelRepositoryError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::NameConflict {
                public_name,
                owners,
            }
        )) if public_name == "Zeta"
            && owners.len() == 1
            && owners[0].logical_model_id == zeta.detail.logical_model.id
            && owners[0].base_name == "Zeta"
    ));
    let derived_conflict = LogicalModelRepository::create_at(
        database.runtime().as_ref(),
        create_input("Zeta-fast", 21, false),
        1_004,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        derived_conflict,
        LogicalModelRepositoryError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::NameConflict {
                public_name,
                owners,
            }
        ) if public_name == "Zeta-fast"
            && owners.len() == 1
            && owners[0].logical_model_id == zeta.detail.logical_model.id
            && owners[0].base_name == "Zeta"
    ));

    let list = LogicalModelRepository::list(
        database.runtime().as_ref(),
        LogicalModelListFilter::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        list.iter()
            .map(|detail| detail.logical_model.name.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "Zeta", "alpha"]
    );
    assert_eq!(
        LogicalModelRepository::list(
            database.runtime().as_ref(),
            LogicalModelListFilter {
                q: Some("PHYSICAL-EMBED".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .len(),
        1
    );
    assert_eq!(
        LogicalModelRepository::list(
            database.runtime().as_ref(),
            LogicalModelListFilter {
                q: Some("disabled provider".to_string()),
                is_enabled: Some(true),
                model_kind: Some(ModelKind::Chat),
                target_model_id: Some(20),
            },
        )
        .await
        .unwrap()
        .len(),
        2
    );
    assert!(
        LogicalModelRepository::get_by_name(database.runtime().as_ref(), "zeta")
            .await
            .unwrap()
            .is_none(),
        "exact public names must remain case-sensitive"
    );

    let model_delete =
        crate::model::ModelRepository::delete_with_dependents(database.runtime().as_ref(), 21)
            .await
            .expect_err("an active Logical Model must protect its physical Model target");
    assert!(matches!(
        model_delete,
        crate::model::ModelDeleteError::LogicalModelReferences {
            model_id: 21,
            logical_model_ids,
        } if logical_model_ids == vec![alpha.detail.logical_model.id]
    ));
    assert!(
        crate::model::ModelRepository::get_by_id(database.runtime().as_ref(), 21)
            .await
            .is_ok(),
        "rejected Model delete must roll back its soft-delete write"
    );

    let provider_delete = crate::provider::ProviderRepository::delete_with_dependents(
        database.runtime().as_ref(),
        10,
    )
    .await
    .expect_err("active Logical Models must protect their physical target Provider");
    let crate::provider::ProviderDeleteError::LogicalModelReferences {
        provider_id,
        references,
    } = provider_delete
    else {
        panic!("unexpected Provider delete error: {provider_delete:?}");
    };
    assert_eq!(provider_id, 10);
    let mut actual_references = references
        .into_iter()
        .map(|reference| (reference.logical_model_id, reference.target_model_id))
        .collect::<Vec<_>>();
    actual_references.sort_unstable();
    let mut expected_references = vec![
        (zeta.detail.logical_model.id, 20),
        (alpha.detail.logical_model.id, 21),
        (lower_alpha.detail.logical_model.id, 20),
    ];
    expected_references.sort_unstable();
    assert_eq!(actual_references, expected_references);
    assert!(
        crate::provider::ProviderRepository::get_by_id(database.runtime().as_ref(), 10)
            .await
            .is_ok(),
        "rejected Provider delete must roll back the whole dependent soft-delete transaction"
    );
    assert_eq!(
        LogicalModelRepository::list(
            database.runtime().as_ref(),
            LogicalModelListFilter::default(),
        )
        .await
        .expect("rejected target deletes must leave the Logical catalog loadable")
        .len(),
        3
    );

    let zeta_id = zeta.detail.logical_model.id;
    let unchanged = LogicalModelRepository::update_at(
        database.runtime().as_ref(),
        zeta_id,
        UpdateLogicalModelInput {
            description: Some(" operator alias ".to_string()),
            is_enabled: true,
            expected_revision: 0,
        },
        2_000,
    )
    .await
    .unwrap();
    assert!(!unchanged.changed);
    assert_eq!(unchanged.detail.logical_model.updated_at, 1_000);
    assert_eq!(unchanged.detail.logical_model.revision, 0);

    let updated = LogicalModelRepository::update_at(
        database.runtime().as_ref(),
        zeta_id,
        UpdateLogicalModelInput {
            description: None,
            is_enabled: false,
            expected_revision: 0,
        },
        2_001,
    )
    .await
    .unwrap();
    assert!(updated.changed);
    assert_eq!(updated.detail.logical_model.revision, 1);
    assert_eq!(updated.detail.logical_model.updated_at, 2_001);
    assert_eq!(updated.detail.logical_model.name, "Zeta");
    assert_eq!(updated.detail.logical_model.target_model_id, 20);
    assert_eq!(updated.detail.logical_model.model_kind, ModelKind::Chat);
    assert!(matches!(
        LogicalModelRepository::update_at(
            database.runtime().as_ref(),
            zeta_id,
            UpdateLogicalModelInput {
                description: None,
                is_enabled: false,
                expected_revision: 0,
            },
            2_002,
        )
        .await,
        Err(LogicalModelRepositoryError::RevisionConflict {
            logical_model_id,
            expected: 0,
            actual: 1,
        }) if logical_model_id == zeta_id
    ));

    let rename_input = RenameLogicalModelInput {
        name: "Beta".to_string(),
        expected_revision: 1,
    };
    let rename_preview = LogicalModelRepository::preview_rename(
        database.runtime().as_ref(),
        zeta_id,
        rename_input.clone(),
    )
    .await
    .unwrap();
    database
        .execute_unbounded_fixture_batch(
            "UPDATE request_patch_variant SET updated_at=2 WHERE id=1000;",
        )
        .await;
    assert!(matches!(
        LogicalModelRepository::apply_rename_at(
            database.runtime().as_ref(),
            zeta_id,
            rename_input.clone(),
            rename_preview.impact.contract_version(),
            rename_preview.state_fingerprint,
            2_003,
        )
        .await,
        Err(LogicalModelRepositoryError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::StateConflict { .. }
        ))
    ));
    let unchanged_after_stale =
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), zeta_id)
            .await
            .unwrap();
    assert_eq!(unchanged_after_stale.logical_model.name, "Zeta");
    assert_eq!(unchanged_after_stale.logical_model.revision, 1);
    let rename_preview = LogicalModelRepository::preview_rename(
        database.runtime().as_ref(),
        zeta_id,
        rename_input.clone(),
    )
    .await
    .unwrap();
    let renamed = LogicalModelRepository::apply_rename_at(
        database.runtime().as_ref(),
        zeta_id,
        rename_input,
        rename_preview.impact.contract_version(),
        rename_preview.state_fingerprint,
        2_003,
    )
    .await
    .unwrap();
    assert!(renamed.changed);
    assert_eq!(renamed.detail.logical_model.name, "Beta");
    assert_eq!(renamed.detail.logical_model.revision, 2);
    assert_eq!(renamed.detail.logical_model.updated_at, 2_003);
    let rename_conflict = LogicalModelRepository::preview_rename(
        database.runtime().as_ref(),
        alpha.detail.logical_model.id,
        RenameLogicalModelInput {
            name: "Beta-fast".to_string(),
            expected_revision: 0,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        rename_conflict,
        LogicalModelRepositoryError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::NameConflict {
                public_name,
                owners,
            }
        ) if public_name == "Beta-fast"
            && owners.len() == 1
            && owners[0].logical_model_id == zeta_id
            && owners[0].base_name == "Beta"
    ));
    assert!(matches!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), i64::MAX).await,
        Err(LogicalModelRepositoryError::NotFound { logical_model_id })
            if logical_model_id == i64::MAX
    ));

    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE logical_model SET model_kind = 'EMBEDDING' WHERE id = {zeta_id};"
        ))
        .await;
    assert!(matches!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), zeta_id).await,
        Err(LogicalModelRepositoryError::Invariant { logical_model_id, .. })
            if logical_model_id == zeta_id
    ));
}

#[tokio::test]
async fn sqlite_logical_model_repository_contract() {
    let database = TestDatabase::new_sqlite_default("r51-logical-model-repository.sqlite").await;
    exercise_repository_contract(&database).await;
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R51_POSTGRES_URL database"]
async fn postgres_logical_model_repository_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_repository_contract(&database).await;
}
