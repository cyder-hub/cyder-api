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

const POSTGRES_URL_ENV: &str = "CYDER_R52_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r52_migration_test";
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
    ProviderRepository::create_optional(
        database.runtime().as_ref(),
        &NewProvider {
            id: provider_id,
            provider_key: provider_key.to_string(),
            name: format!("Provider {provider_id}"),
            is_enabled: enabled,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        None,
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
    let provider_deletion =
        LogicalModelLifecycleRepository::preview_delete_provider(database.runtime().as_ref(), 12)
            .await
            .unwrap();
    assert_eq!(provider_deletion.projection.physical_models().len(), 1);
    assert_eq!(provider_deletion.projection.logical_models().len(), 1);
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
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R52_POSTGRES_URL database"]
async fn postgres_terminal_lifecycle_repository_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_terminal_lifecycle_contract(&database).await;
}
