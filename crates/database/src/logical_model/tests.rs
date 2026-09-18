use super::*;
use crate::TestDatabase;

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_schema_test";
const POSTGRES_USER: &str = "postgres";

async fn seed_targets(database: &TestDatabase) {
    let blob32 = match database.runtime().backend() {
        crate::runtime::DatabaseBackendKind::Postgres => "decode(repeat('00', 32), 'hex')",
        crate::runtime::DatabaseBackendKind::Sqlite => {
            "X'0000000000000000000000000000000000000000000000000000000000000000'"
        }
    };
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES
                (10, 10, 'disabled-provider', 'Disabled Provider', 0, NULL, 1, 1),
                (11, 11, 'deleted-provider', 'Deleted Provider', 0, 2, 1, 2),
                (12, 12, 'unreferenced-provider', 'Unreferenced Provider', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, channel_type, config_structure_version, config_json, created_at
             ) VALUES
                (10, 10, 1, 'Disabled Provider', FALSE, 'QUEUE', 'OPENAI', 1, '{{\"base_url_override\":null,\"use_proxy\":false}}', 1),
                (11, 11, 1, 'Deleted Provider', TRUE, 'QUEUE', 'GEMINI', 1, '{{\"base_url_override\":null,\"use_proxy\":false}}', 1),
                (12, 12, 1, 'Unreferenced Provider', FALSE, 'QUEUE', 'OPENAI', 1, '{{\"base_url_override\":null,\"use_proxy\":false}}', 1);
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES
                (20, 10, 20, 'physical-chat', 'CHAT', 'METERED', NULL, 0, NULL, 1, 1),
                (21, 10, 21, 'physical-embedding', 'EMBEDDING', 'FREE', NULL, 0, NULL, 1, 1),
                (22, 10, 22, 'deleted-model', 'CHAT', 'METERED', NULL, 0, 2, 1, 2),
                (23, 11, 23, 'orphaned-model', 'CHAT', 'METERED', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES
                (20, 20, 10, 1, 'physical-chat', 'upstream-chat', FALSE, TRUE, 1),
                (21, 21, 10, 1, 'physical-embedding', 'physical-embedding', TRUE, TRUE, 1),
                (22, 22, 10, 1, 'deleted-model', 'deleted-model', TRUE, TRUE, 1),
                (23, 23, 11, 1, 'orphaned-model', 'orphaned-model', TRUE, TRUE, 1);
             INSERT INTO request_patch_variant (
                id, provider_id, request_contract, model_id, current_version_id, current_suffix,
                revision, deleted_at, created_at, updated_at
             ) VALUES (1000, 10, 'CHAT_COMPLETIONS', NULL, 1000, 'fast', 0, NULL, 1, 1);
             INSERT INTO request_patch_variant_version (
                id, variant_id, version_no, suffix, is_enabled, expose_in_models,
                rules_schema_version, rules_payload, payload_hash, created_at
             ) VALUES (1000, 1000, 1, 'fast', TRUE, TRUE, 1, '[]', {blob32}, 1);
             COMMIT;"
        ))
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
    .expect("disabled Provider/Model must not block Logical configuration");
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
    // An unrelated Provider can become relevant after a channel switch. Keep it
    // in the configuration fence even when the namespace itself is unchanged.
    for (version_id, channel_config) in [
        (
            12001,
            cyder_domain::channel::ChannelConfig::Gemini(
                cyder_domain::channel::KnownApiRootConfig::for_channel(
                    cyder_domain::channel::ChannelType::Gemini,
                ),
            ),
        ),
        (
            12002,
            cyder_domain::channel::ChannelConfig::Openai(Default::default()),
        ),
    ] {
        let preview = LogicalModelRepository::preview_rename(
            database.runtime().as_ref(),
            zeta_id,
            rename_input.clone(),
        )
        .await
        .unwrap();
        let before = crate::logical_public_name::LogicalPublicNameRepository::snapshot(
            database.runtime().as_ref(),
        )
        .await
        .unwrap();
        let provider =
            crate::provider::ProviderVersionedRepository::get(database.runtime().as_ref(), 12)
                .await
                .unwrap();
        crate::provider::ProviderVersionedRepository::update_provider(
            database.runtime().as_ref(),
            12,
            provider.root.revision,
            version_id,
            version_id,
            cyder_domain::provider::ProviderVersionDraft {
                name: provider.current.name.clone(),
                is_enabled: provider.current.is_enabled,
                credential_selection_mode: provider.current.credential_selection_mode.clone(),
                channel_type: channel_config.channel_type(),
                config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config,
            },
            None,
        )
        .await
        .unwrap();
        let after = crate::logical_public_name::LogicalPublicNameRepository::snapshot(
            database.runtime().as_ref(),
        )
        .await
        .unwrap();
        assert_eq!(before.registry, after.registry);
        assert_eq!(before.state.patch_variants, after.state.patch_variants);
        assert!(matches!(
            LogicalModelRepository::apply_rename_at(
                database.runtime().as_ref(),
                zeta_id,
                rename_input.clone(),
                preview.impact.contract_version(),
                preview.state_fingerprint,
                2_003,
            )
            .await,
            Err(LogicalModelRepositoryError::PublicName(
                crate::logical_public_name::LogicalPublicNameRepositoryError::StateConflict { .. }
            ))
        ));
        let retained = LogicalModelRepository::get_by_id(database.runtime().as_ref(), zeta_id)
            .await
            .unwrap();
        assert_eq!(retained.logical_model.name, "Zeta");
        assert_eq!(retained.logical_model.revision, 1);
    }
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
}

#[tokio::test]
async fn sqlite_logical_model_repository_contract() {
    let database = TestDatabase::new_sqlite_default("r51-logical-model-repository.sqlite").await;
    exercise_repository_contract(&database).await;
}

#[tokio::test]
async fn sqlite_terminal_logical_identity_is_database_immutable() {
    let database = TestDatabase::new_sqlite_default("r99-logical-identity-immutable.sqlite").await;
    seed_targets(&database).await;
    let created = LogicalModelRepository::create_at(
        database.runtime().as_ref(),
        create_input("identity-still-chat", 20, true),
        1_000,
    )
    .await
    .unwrap();
    assert!(
        database
            .execute_sqlite_batch(format!(
                "UPDATE logical_model SET model_kind = 'EMBEDDING' WHERE id = {};",
                created.detail.logical_model.id
            ))
            .await
            .is_err()
    );
    assert_eq!(
        LogicalModelRepository::get_by_id(
            database.runtime().as_ref(),
            created.detail.logical_model.id,
        )
        .await
        .unwrap()
        .logical_model
        .model_kind,
        ModelKind::Chat
    );
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL cyder_schema_test"]
async fn postgres_logical_model_repository_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let host_port = database_url
        .strip_prefix("postgres://")
        .or_else(|| database_url.strip_prefix("postgresql://"))
        .and_then(|u| u.split_once('/'))
        .filter(|(_, db)| *db == POSTGRES_DATABASE)
        .map(|(authority, _)| authority.rsplit('@').next().unwrap_or_default());
    assert!(
        !database_url.contains('?')
            && !database_url.contains('#')
            && host_port.is_some_and(|h| h
                .strip_prefix("127.0.0.1:")
                .or_else(|| h.strip_prefix("localhost:"))
                .or_else(|| h.strip_prefix("[::1]:"))
                .is_some_and(|p| !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && p.parse::<u16>().is_ok_and(|p| p != 0))),
        "Logical repository PG reset requires dedicated single-loopback URL without overrides"
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_repository_contract(&database).await;
}
