use super::*;
use crate::{
    TestDatabase,
    api_key::{
        ApiKeyRepository, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable,
    },
    logical_model::LogicalModelRepository,
    model::ModelRepository,
    provider::{NewProvider, ProviderRepository},
    runtime::{DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::{
    api_key::ApiKeyAclRuleInput,
    credit::AccountCurrency,
    enums::{Action, BillingMode, ModelKind, ProviderApiKeyMode, RuleScope},
    logical_model::CreateLogicalModelInput,
};
use diesel::{QueryableByName, sql_types::BigInt};

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_schema_test";
const POSTGRES_USER: &str = "postgres";

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

async fn count(database: &TestDatabase, sql: impl Into<String>) -> i64 {
    let sql = sql.into();
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(sql),
                        &mut **conn,
                    )
                    .await
                    .map(|value| value.count)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .expect("lifecycle count query should succeed")
}

async fn create_provider_model(
    database: &TestDatabase,
    provider_id: i64,
    provider_key: &str,
    enabled: bool,
    model_name: &str,
    model_kind: ModelKind,
) -> cyder_domain::model::Model {
    let channel_config = cyder_domain::channel::ChannelConfig::Openai(Default::default());
    ProviderRepository::create(
        database.runtime().as_ref(),
        &NewProvider {
            id: provider_id,
            provider_key: provider_key.to_string(),
            name: format!("Provider {provider_id}"),
            is_enabled: enabled,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: channel_config.channel_type(),
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config,
        },
    )
    .await
    .unwrap();
    ModelRepository::create(
        database.runtime().as_ref(),
        provider_id,
        model_name,
        None,
        model_kind,
        BillingMode::Free,
        enabled,
    )
    .await
    .unwrap()
}

async fn create_logical_acl(database: &TestDatabase, logical_model_id: i64, name: &str) -> i64 {
    let created = ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &CreateApiKeyPayload {
            name: name.to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: Some(vec![ApiKeyAclRuleInput {
                id: None,
                effect: Action::Allow,
                scope: RuleScope::LogicalModel,
                provider_id: None,
                model_id: None,
                logical_model_id: Some(logical_model_id),
                priority: 1,
                is_enabled: Some(true),
                description: Some("lifecycle dependency".to_string()),
            }]),
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Usd,
                opening_balance_micros: 0,
                replenishment_plan: RequiredNullable(None),
            },
        },
    )
    .await
    .unwrap();
    created.detail.id
}

fn credential_fixture(id: i64, provider_id: i64) -> crate::provider::NewProviderApiKey {
    // Storage-envelope fixture only; no real upstream authentication material.
    crate::provider::NewProviderApiKey {
        id,
        provider_id,
        credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
        description: None,
        key_prefix: "fixture".into(),
        key_last4: "1234".into(),
        encrypted_secret: crate::StoredSecretEnvelope::new(
            vec![1, 2],
            vec![1; 24],
            1,
            "01".repeat(32),
        ),
        secret_hmac: "fixture-hmac".into(),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    }
}

async fn create_patch(
    database: &TestDatabase,
    provider_id: i64,
    model_id: Option<i64>,
    suffix: &str,
) -> crate::request_patch::RequestPatchVariantAggregate {
    crate::request_patch::RequestPatchVariantRepository::create(
        database,
        &cyder_domain::request_patch::RequestPatchVariantInput {
            provider_id,
            request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
            model_id,
            suffix: Some(suffix.into()),
            enabled: model_id.is_none(),
            expose_in_models: false,
            rules: if model_id.is_some() {
                vec![]
            } else {
                vec![cyder_domain::request_patch::RequestPatchRuleInput {
                    placement: cyder_domain::enums::RequestPatchPlacement::Body,
                    target: "/temperature".into(),
                    operation: cyder_domain::enums::RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!(0.2))),
                    description: None,
                }]
            },
        },
    )
    .await
    .unwrap()
}

async fn exercise_terminal_lifecycle_contract(database: &TestDatabase) {
    let first = create_provider_model(
        database,
        10,
        "provider-a",
        true,
        "physical-a",
        ModelKind::Chat,
    )
    .await;
    let second = create_provider_model(
        database,
        11,
        "provider-b",
        false,
        "physical-b",
        ModelKind::Chat,
    )
    .await;
    let embedding = ModelRepository::create(
        database.runtime().as_ref(),
        10,
        "physical-embedding",
        None,
        ModelKind::Embedding,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();

    let published = LogicalModelLifecycleRepository::quick_publish_at(
        database.runtime().as_ref(),
        first.id,
        Some("Shared".to_string()),
        10,
    )
    .await
    .unwrap();
    let QuickPublishRepositoryOutcome::Created { logical_model } = published else {
        panic!("first quick publish must create a terminal Logical Model")
    };
    assert_eq!(logical_model.revision, 0);
    assert!(matches!(
        LogicalModelLifecycleRepository::quick_publish_at(
            database.runtime().as_ref(),
            first.id,
            Some("Shared".to_string()),
            11,
        )
        .await
        .unwrap(),
        QuickPublishRepositoryOutcome::Unchanged { .. }
    ));
    assert!(matches!(
        LogicalModelLifecycleRepository::quick_publish(
            database.runtime().as_ref(),
            second.id,
            Some("Shared".to_string()),
        )
        .await
        .unwrap(),
        QuickPublishRepositoryOutcome::SwitchRequiresConfirmation { .. }
    ));
    assert!(matches!(
        LogicalModelLifecycleRepository::preview_target_switch(
            database.runtime().as_ref(),
            logical_model.id,
            embedding.id,
            0,
        )
        .await,
        Err(LifecycleRepositoryError::LogicalValidation(
            LogicalModelValidationError::TargetModelKindMismatch
        ))
    ));

    let preview = LogicalModelLifecycleRepository::preview_target_switch(
        database.runtime().as_ref(),
        logical_model.id,
        second.id,
        0,
    )
    .await
    .unwrap();
    let switched = LogicalModelLifecycleRepository::apply_target_switch_at(
        database.runtime().as_ref(),
        logical_model.id,
        second.id,
        0,
        LIFECYCLE_CONTRACT_VERSION,
        preview.state_fingerprint,
        20,
    )
    .await
    .unwrap();
    assert!(switched.changed);
    assert_eq!(switched.logical_model.unwrap().revision, 1);
    assert_eq!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), logical_model.id)
            .await
            .unwrap()
            .logical_model
            .target_model_id,
        second.id
    );

    let stale = LogicalModelLifecycleRepository::preview_target_switch(
        database.runtime().as_ref(),
        logical_model.id,
        first.id,
        1,
    )
    .await
    .unwrap();
    database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE logical_model SET updated_at = updated_at + 1 WHERE id = {};",
            logical_model.id
        ))
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_target_switch_at(
            database.runtime().as_ref(),
            logical_model.id,
            first.id,
            1,
            LIFECYCLE_CONTRACT_VERSION,
            stale.state_fingerprint,
            21,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));

    let api_key_id = create_logical_acl(database, logical_model.id, "lifecycle-logical-key").await;
    let channel_preview = LogicalModelLifecycleRepository::preview_delete_logical_model(
        database.runtime().as_ref(),
        logical_model.id,
    )
    .await
    .unwrap();
    let provider = crate::provider::ProviderVersionedRepository::get(database, 11)
        .await
        .unwrap();
    let config = cyder_domain::channel::ChannelConfig::Gemini(
        cyder_domain::channel::KnownApiRootConfig::for_channel(
            cyder_domain::channel::ChannelType::Gemini,
        ),
    );
    crate::provider::ProviderVersionedRepository::update_provider(
        database,
        11,
        provider.root.revision,
        11001,
        100,
        cyder_domain::provider::ProviderVersionDraft {
            name: provider.current.name.clone(),
            is_enabled: provider.current.is_enabled,
            credential_selection_mode: provider.current.credential_selection_mode.clone(),
            channel_type: config.channel_type(),
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: config,
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(channel_preview.projection.contract_version(), 3);
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_logical_model(
            database,
            logical_model.id,
            3,
            channel_preview.state_fingerprint
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert!(
        LogicalModelRepository::get_by_id(database, logical_model.id)
            .await
            .is_ok()
    );
    assert!(
        crate::api_key_acl_rule::ApiKeyAclRuleRepository::list_by_api_key_id(database, api_key_id)
            .await
            .unwrap()[0]
            .is_enabled
    );
    let deletion = LogicalModelLifecycleRepository::preview_delete_logical_model(
        database.runtime().as_ref(),
        logical_model.id,
    )
    .await
    .unwrap();
    assert_eq!(deletion.projection.acl_rule_count(), 1);
    LogicalModelLifecycleRepository::apply_delete_logical_model(
        database.runtime().as_ref(),
        logical_model.id,
        LIFECYCLE_CONTRACT_VERSION,
        deletion.state_fingerprint,
    )
    .await
    .unwrap();
    assert!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), logical_model.id)
            .await
            .is_err()
    );
    let current_acl = crate::api_key_acl_rule::ApiKeyAclRuleRepository::list_by_api_key_id(
        database.runtime().as_ref(),
        api_key_id,
    )
    .await
    .unwrap();
    assert_eq!(current_acl.len(), 1);
    assert!(!current_acl[0].is_enabled);
    assert_eq!(
        count(
            database,
            format!(
                "SELECT COUNT(*) AS count FROM api_key_version_acl_rule WHERE logical_model_id = {}",
                logical_model.id
            ),
        )
        .await,
        2,
        "the superseded ACL and current disabled ACL must both remain immutable"
    );

    let provider_model = create_provider_model(
        database,
        12,
        "provider-delete",
        true,
        "provider-child",
        ModelKind::Chat,
    )
    .await;
    let provider_logical = LogicalModelRepository::create(
        database.runtime().as_ref(),
        CreateLogicalModelInput {
            name: "ProviderPublic".to_string(),
            description: None,
            target_model_id: provider_model.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap()
    .detail
    .logical_model;
    let parent_patch = create_patch(database, 12, None, "fast").await;
    let model_patch = create_patch(database, 12, Some(provider_model.id), "quiet").await;
    crate::provider::ProviderApiKeyRepository::insert(database, &credential_fixture(12200, 12))
        .await
        .unwrap();
    let provider_deletion =
        LogicalModelLifecycleRepository::preview_delete_provider(database.runtime().as_ref(), 12)
            .await
            .unwrap();
    assert_eq!(provider_deletion.projection.physical_models().len(), 1);
    assert_eq!(provider_deletion.projection.logical_models().len(), 1);
    assert_eq!(
        provider_deletion
            .projection
            .dependents()
            .iter()
            .filter(|dependent| dependent.kind == LifecycleDependentKind::RequestPatchVariant)
            .count(),
        2
    );
    assert_eq!(
        provider_deletion
            .projection
            .dependents()
            .iter()
            .filter(|dependent| dependent.kind == LifecycleDependentKind::ProviderCredential)
            .count(),
        1
    );
    let encoded = serde_json::to_string(&provider_deletion).unwrap();
    assert!(!encoded.contains("fixture-hmac"));
    assert!(!encoded.contains("secret_ciphertext"));
    LogicalModelLifecycleRepository::apply_delete_provider(
        database.runtime().as_ref(),
        12,
        LIFECYCLE_CONTRACT_VERSION,
        provider_deletion.state_fingerprint,
    )
    .await
    .unwrap();
    assert!(
        ProviderRepository::get_by_id(database.runtime().as_ref(), 12)
            .await
            .is_err()
    );
    assert!(
        ModelRepository::get_by_id(database.runtime().as_ref(), provider_model.id)
            .await
            .is_err()
    );
    assert!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), provider_logical.id)
            .await
            .is_err()
    );
    assert_eq!(count(database, "SELECT count(*) AS count FROM provider_credential WHERE id=12200
        AND deleted_at IS NOT NULL AND is_enabled=FALSE AND secret_ciphertext IS NULL
        AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL
        AND secret_hmac IS NULL").await, 1);
    assert!(
        crate::provider::ProviderApiKeyRepository::insert(database, &credential_fixture(12201, 12))
            .await
            .is_err()
    );
    assert_eq!(
        count(
            database,
            "SELECT count(*) AS count FROM provider_credential WHERE id=12201"
        )
        .await,
        0
    );
    for original in [parent_patch, model_patch] {
        let deleted =
            crate::request_patch::RequestPatchVariantRepository::get(database, original.variant.id)
                .await
                .unwrap();
        assert!(deleted.variant.deleted_at.is_some());
        assert_eq!(
            deleted.variant.current_version_id,
            original.variant.current_version_id
        );
        assert_eq!(deleted.variant.is_enabled, original.variant.is_enabled);
        assert_eq!(deleted.rules, original.rules);
    }
    exercise_model_only_patch_delete(database).await;
}

async fn exercise_model_only_patch_delete(database: &TestDatabase) {
    let model = create_provider_model(
        database,
        13,
        "model-delete-provider",
        true,
        "selected-model",
        ModelKind::Chat,
    )
    .await;
    let sibling = ModelRepository::create(
        database,
        13,
        "sibling-model",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .unwrap();
    let parent = create_patch(database, 13, None, "base-owner").await;
    let owned = create_patch(database, 13, Some(model.id), "quiet").await;
    let sibling_patch = create_patch(database, 13, Some(sibling.id), "quiet").await;
    let preview = LogicalModelLifecycleRepository::preview_delete_model(database, model.id)
        .await
        .unwrap();
    assert_eq!(
        preview
            .projection
            .dependents()
            .iter()
            .filter(|dependent| dependent.kind == LifecycleDependentKind::RequestPatchVariant)
            .count(),
        1
    );
    LogicalModelLifecycleRepository::apply_delete_model(
        database,
        model.id,
        3,
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    assert!(
        ModelRepository::get_by_id(database, model.id)
            .await
            .is_err()
    );
    assert!(
        ModelRepository::get_by_id(database, sibling.id)
            .await
            .is_ok()
    );
    assert!(ProviderRepository::get_by_id(database, 13).await.is_ok());
    let deleted =
        crate::request_patch::RequestPatchVariantRepository::get(database, owned.variant.id)
            .await
            .unwrap();
    assert!(deleted.variant.deleted_at.is_some());
    assert_eq!(
        deleted.variant.current_version_id,
        owned.variant.current_version_id
    );
    assert_eq!(deleted.rules, owned.rules);
    for preserved in [parent, sibling_patch] {
        assert_eq!(
            crate::request_patch::RequestPatchVariantRepository::get(
                database,
                preserved.variant.id
            )
            .await
            .unwrap(),
            preserved
        );
    }
}

#[tokio::test]
async fn sqlite_terminal_lifecycle_repository_contract() {
    let database = TestDatabase::new_sqlite_default("r99-lifecycle-repository.sqlite").await;
    exercise_terminal_lifecycle_contract(&database).await;
}

#[tokio::test]
async fn sqlite_terminal_lifecycle_apply_failure_rolls_back_every_write() {
    let database = TestDatabase::new_sqlite_default("r99-lifecycle-rollback.sqlite").await;
    let model = create_provider_model(
        &database,
        90,
        "rollback-provider",
        true,
        "rollback-model",
        ModelKind::Chat,
    )
    .await;
    let logical = LogicalModelRepository::create(
        database.runtime().as_ref(),
        CreateLogicalModelInput {
            name: "RollbackLogical".to_string(),
            description: None,
            target_model_id: model.id,
            is_enabled: true,
        },
    )
    .await
    .unwrap()
    .detail
    .logical_model;
    let api_key_id = create_logical_acl(&database, logical.id, "rollback-key").await;
    let preview = LogicalModelLifecycleRepository::preview_delete_model(
        database.runtime().as_ref(),
        model.id,
    )
    .await
    .unwrap();
    database
        .execute_sqlite_batch(
            "CREATE TRIGGER fail_terminal_lifecycle_acl_copy
             BEFORE INSERT ON api_key_version
             BEGIN
                 SELECT RAISE(ABORT, 'injected lifecycle ACL failure');
             END;",
        )
        .await
        .unwrap();
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_model(
            database.runtime().as_ref(),
            model.id,
            LIFECYCLE_CONTRACT_VERSION,
            preview.state_fingerprint,
        )
        .await,
        Err(LifecycleRepositoryError::Database { .. })
    ));
    assert!(
        ModelRepository::get_by_id(database.runtime().as_ref(), model.id)
            .await
            .is_ok()
    );
    assert!(
        LogicalModelRepository::get_by_id(database.runtime().as_ref(), logical.id)
            .await
            .is_ok()
    );
    assert_eq!(
        crate::api_key_acl_rule::ApiKeyAclRuleRepository::list_by_api_key_id(
            database.runtime().as_ref(),
            api_key_id,
        )
        .await
        .unwrap()
        .len(),
        1
    );
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres_terminal_lifecycle_repository_contract() {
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
        "lifecycle PG reset requires dedicated single-loopback URL without overrides"
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_terminal_lifecycle_contract(&database).await;
}
