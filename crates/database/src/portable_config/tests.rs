use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use cyder_domain::{
    api_key::hash_api_key,
    credit::AccountCurrency,
    portable_config::{SafeInsertSummary, SafeModuleSummary},
};
use diesel::{QueryableByName, sql_types::BigInt};

use super::{
    CONFIGURATION_REGISTRY_TABLES, PortableConfigApplyApiKey, PortableConfigApplyCreditAccount,
    PortableConfigApplyGraph, PortableConfigApplyOutcome, PortableConfigApplyProvider,
    PortableConfigImportReceipt, apply, apply_with_commit_hook, clear_apply_failpoint,
    set_apply_failpoint,
};
use crate::runtime::{DatabaseWorkload, RuntimeConnection};
use crate::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState, TestDatabase, portable_config::PortableConfigApplyError,
};

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

fn target_tables() -> Vec<(String, u64)> {
    CONFIGURATION_REGISTRY_TABLES
        .iter()
        .map(|table| ((*table).to_string(), 0))
        .collect()
}

fn empty_counts() -> SafeInsertSummary {
    SafeInsertSummary {
        providers: 0,
        sources: 0,
        provider_credentials: 0,
        physical_models: 0,
        source_selections: 0,
        logical_models: 0,
        patch_variants: 0,
        patch_rules: 0,
        rate_cards: 0,
        rate_versions: 0,
        price_bands: 0,
        price_items: 0,
        time_windows: 0,
        model_bindings: 0,
        promotions: 0,
        api_keys: 0,
        skipped_existing: 0,
        skipped_expired: 0,
    }
}

fn graph(manifest_id: &str, digest: &str, with_key: bool) -> PortableConfigApplyGraph {
    let provider = PortableConfigApplyProvider {
        id: 10_001,
        provider_key: format!("provider-{}", &digest[..6]),
        name: "Portable Provider".to_string(),
        is_enabled: false,
        provider_api_key_mode: "QUEUE".to_string(),
        created_at: 100,
        updated_at: 100,
    };
    let api_keys = if with_key {
        vec![PortableConfigApplyApiKey {
            id: 10_002,
            api_key_hash: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                .to_string(),
            key_prefix: "cyder-".to_string(),
            key_last4: "0001".to_string(),
            name: "Imported key".to_string(),
            description: Some("test".to_string()),
            expires_at: Some(200),
            secret: None,
            can_reveal: false,
            created_at: 100,
            updated_at: 100,
            credit_account: PortableConfigApplyCreditAccount {
                id: 10_003,
                api_key_id: 10_002,
                currency: AccountCurrency::Cny,
                revision: 0,
                created_at: 100,
                updated_at: 100,
            },
        }]
    } else {
        Vec::new()
    };
    let mut counts = empty_counts();
    counts.providers = 1;
    counts.api_keys = api_keys.len() as u64;
    let mut modules = SafeModuleSummary::empty();
    modules.providers = 1;
    modules.api_keys = api_keys.len() as u64;
    PortableConfigApplyGraph {
        manifest_id: manifest_id.to_string(),
        package_digest: digest.to_string(),
        exported_at: 50,
        apply_now: 100,
        providers: vec![provider],
        provider_credentials: Vec::new(),
        sources: Vec::new(),
        physical_models: Vec::new(),
        source_selections: Vec::new(),
        logical_models: Vec::new(),
        patch_variants: Vec::new(),
        patch_rules: Vec::new(),
        rate_cards: Vec::new(),
        rate_versions: Vec::new(),
        price_bands: Vec::new(),
        price_items: Vec::new(),
        time_windows: Vec::new(),
        model_bindings: Vec::new(),
        promotions: Vec::new(),
        api_keys,
        target_configuration_tables: target_tables(),
        target_key_verifiers: BTreeSet::new(),
        counts,
        source_module_summary: modules,
    }
}

fn empty_graph(manifest_id: &str, digest: &str) -> PortableConfigApplyGraph {
    let counts = empty_counts();
    PortableConfigApplyGraph {
        manifest_id: manifest_id.to_string(),
        package_digest: digest.to_string(),
        exported_at: 1,
        apply_now: 2,
        providers: Vec::new(),
        provider_credentials: Vec::new(),
        sources: Vec::new(),
        physical_models: Vec::new(),
        source_selections: Vec::new(),
        logical_models: Vec::new(),
        patch_variants: Vec::new(),
        patch_rules: Vec::new(),
        rate_cards: Vec::new(),
        rate_versions: Vec::new(),
        price_bands: Vec::new(),
        price_items: Vec::new(),
        time_windows: Vec::new(),
        model_bindings: Vec::new(),
        promotions: Vec::new(),
        api_keys: Vec::new(),
        target_configuration_tables: target_tables(),
        target_key_verifiers: BTreeSet::new(),
        counts,
        source_module_summary: SafeModuleSummary::empty(),
    }
}

#[test]
fn portable_config_persistence_debug_redacts_key_hints() {
    let envelope = StoredSecretEnvelope::new(vec![1], vec![2], 1, "a".repeat(64));
    let provider = super::ProviderApiKeySnapshot {
        id: 1,
        provider_id: 2,
        description: None,
        key_prefix: "provider-prefix".to_string(),
        key_last4: "2468".to_string(),
        secret: StoredProviderSecretEnvelopeState::Complete(StoredProviderSecretEnvelope::new(
            envelope.clone(),
            "b".repeat(64),
        )),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };
    let downstream = super::DownstreamApiKeySnapshot {
        id: 3,
        api_key_hash: "c".repeat(64),
        key_prefix: "downstream-prefix".to_string(),
        key_last4: "1357".to_string(),
        name: "key".to_string(),
        description: None,
        expires_at: None,
        account_currency: "CNY".to_string(),
        secret: StoredSecretEnvelopeState::Complete(envelope.clone()),
    };
    let credential = super::PortableConfigApplyProviderCredential {
        id: 4,
        provider_id: 2,
        description: None,
        key_prefix: "apply-provider-prefix".to_string(),
        key_last4: "9753".to_string(),
        encrypted_secret: envelope,
        secret_hmac: "d".repeat(64),
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
    };

    let rendered = format!("{provider:?}{downstream:?}{credential:?}");
    for sensitive in [
        "provider-prefix",
        "2468",
        "downstream-prefix",
        "1357",
        "apply-provider-prefix",
        "9753",
    ] {
        assert!(!rendered.contains(sensitive), "debug leaked {sensitive}");
    }
}

async fn count(database: &TestDatabase, table: &str) -> i64 {
    let table = table.to_string();
    database
        .runtime()
        .run(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let statement = format!("SELECT COUNT(*) AS count FROM {table}");
                let row = match connection {
                    RuntimeConnection::Sqlite(connection) => {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query(statement),
                            &mut **connection,
                        )
                        .await
                    }
                    RuntimeConnection::Postgres(connection) => {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query(statement),
                            &mut **connection,
                        )
                        .await
                    }
                }
                .map_err(crate::error::PersistenceError::from)?;
                Ok(row.count)
            })
        })
        .await
        .expect("portable config test count should query")
}

#[tokio::test]
async fn apply_commits_full_key_account_projection_and_exact_retry_is_idempotent() {
    let database = TestDatabase::new_sqlite_default("r94-r95-portable-config-apply.sqlite").await;
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174001",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        true,
    );
    let first = apply(&database.runtime(), graph.clone())
        .await
        .expect("first apply should commit");
    assert_eq!(first.outcome, PortableConfigApplyOutcome::Applied);
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
    assert_eq!(count(&database, "provider").await, 1);
    assert_eq!(count(&database, "api_key").await, 1);
    assert_eq!(count(&database, "credit_account").await, 1);
    assert_eq!(count(&database, "credit_balance_projection").await, 1);

    let second = apply(&database.runtime(), graph)
        .await
        .expect("exact receipt retry should succeed");
    assert_eq!(second.outcome, PortableConfigApplyOutcome::AlreadyApplied);
    assert_eq!(second.receipt, first.receipt);
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
    assert_eq!(count(&database, "provider").await, 1);
}

#[tokio::test]
async fn new_commit_invokes_the_commit_owner_hook_before_returning() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-commit-hook.sqlite").await;
    let committed = Arc::new(AtomicBool::new(false));
    let hook_state = Arc::clone(&committed);
    let result = apply_with_commit_hook(
        &database.runtime(),
        graph(
            "123e4567-e89b-42d3-a456-426614174011",
            "1212121212121212121212121212121212121212121212121212121212121212",
            false,
        ),
        move || hook_state.store(true, Ordering::Release),
    )
    .await
    .expect("Apply should commit");

    assert_eq!(result.outcome, PortableConfigApplyOutcome::Applied);
    assert!(committed.load(Ordering::Acquire));
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
async fn postgres17_apply_commits_full_key_account_projection_and_exact_retry_is_idempotent() {
    let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
        .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r94_r95_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174007",
        "abababababababababababababababababababababababababababababababab",
        true,
    );

    let first = apply(&database.runtime(), graph.clone())
        .await
        .expect("first PostgreSQL apply should commit");
    assert_eq!(first.outcome, PortableConfigApplyOutcome::Applied);
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
    assert_eq!(count(&database, "provider").await, 1);
    assert_eq!(count(&database, "api_key").await, 1);
    assert_eq!(count(&database, "credit_account").await, 1);
    assert_eq!(count(&database, "credit_balance_projection").await, 1);

    let second = apply(&database.runtime(), graph)
        .await
        .expect("exact PostgreSQL receipt retry should succeed");
    assert_eq!(second.outcome, PortableConfigApplyOutcome::AlreadyApplied);
    assert_eq!(second.receipt, first.receipt);
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
    assert_eq!(count(&database, "provider").await, 1);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
async fn postgres17_verifier_only_apply_preserves_auth_hash_without_reveal_envelope() {
    let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
        .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r94_r95_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    let presented_secret = "cyder-verifier-fixture";
    let mut graph = graph(
        "123e4567-e89b-42d3-a456-426614174008",
        "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd",
        true,
    );
    graph.api_keys[0].api_key_hash = hash_api_key(presented_secret);
    graph.api_keys[0].expires_at = None;

    let result = apply(&database.runtime(), graph)
        .await
        .expect("verifier-only PostgreSQL apply should commit");
    assert_eq!(result.outcome, PortableConfigApplyOutcome::Applied);

    let imported = crate::api_key::ApiKeyRepository::get_active_by_hash(
        &database.runtime(),
        &hash_api_key(presented_secret),
    )
    .await
    .expect("the presented verifier-only key should authenticate by hash");
    assert!(imported.is_enabled);
    assert_eq!(imported.default_action, cyder_domain::enums::Action::Allow);
    assert_eq!(imported.rate_limit_rpm, None);
    assert_eq!(imported.max_concurrent_requests, None);
    assert_eq!(imported.quota_daily_requests, None);
    assert_eq!(imported.quota_daily_tokens, None);
    assert_eq!(imported.quota_monthly_tokens, None);
    let secret_tuple =
        crate::api_key::ApiKeyRepository::secret_tuple_for_test(&database.runtime(), imported.id)
            .await
            .expect("verifier-only API key secret tuple should load");
    assert!(secret_tuple.0.is_none());
    assert!(secret_tuple.1.is_none());
}

#[tokio::test]
#[ignore = "uses the process-wide test failpoint; run in the focused serial Portable Config suite"]
async fn every_apply_stage_failpoint_rolls_back_rows_and_receipt() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-apply-failpoints.sqlite").await;
    let stages = [
        "providers",
        "provider_credentials",
        "sources",
        "physical_models",
        "source_selections",
        "logical_models",
        "patch_variants",
        "patch_rules",
        "rate_cards",
        "rate_versions",
        "price_bands",
        "price_items",
        "time_windows",
        "model_bindings",
        "promotions",
        "api_keys",
        "credit_accounts",
        "credit_projections",
        "receipt",
        "commit",
    ];
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174002",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        true,
    );

    for stage in stages {
        set_apply_failpoint(stage);
        let result = apply(&database.runtime(), graph.clone()).await;
        clear_apply_failpoint();
        assert!(matches!(
            result,
            Err(PortableConfigApplyError::InjectedFailure(actual)) if actual == stage
        ));
        assert_eq!(count(&database, "provider").await, 0);
        assert_eq!(count(&database, "api_key").await, 0);
        assert_eq!(count(&database, "portable_config_import_receipt").await, 0);
    }

    apply(&database.runtime(), graph)
        .await
        .expect("apply should commit after failpoints are cleared");
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
async fn postgres17_every_apply_stage_failpoint_rolls_back_rows_and_receipt() {
    let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
        .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r94_r95_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    let stages = [
        "providers",
        "provider_credentials",
        "sources",
        "physical_models",
        "source_selections",
        "logical_models",
        "patch_variants",
        "patch_rules",
        "rate_cards",
        "rate_versions",
        "price_bands",
        "price_items",
        "time_windows",
        "model_bindings",
        "promotions",
        "api_keys",
        "credit_accounts",
        "credit_projections",
        "receipt",
        "commit",
    ];
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174009",
        "dededededededededededededededededededededededededededededededede",
        true,
    );

    for stage in stages {
        set_apply_failpoint(stage);
        let result = apply(&database.runtime(), graph.clone()).await;
        clear_apply_failpoint();
        assert!(matches!(
            result,
            Err(PortableConfigApplyError::InjectedFailure(actual)) if actual == stage
        ));
        assert_eq!(count(&database, "provider").await, 0);
        assert_eq!(count(&database, "api_key").await, 0);
        assert_eq!(count(&database, "portable_config_import_receipt").await, 0);
    }

    apply(&database.runtime(), graph)
        .await
        .expect("PostgreSQL apply should commit after failpoints are cleared");
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
}

#[tokio::test]
async fn receipt_conflicts_are_reported_before_clean_target_check() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-apply-conflicts.sqlite").await;
    let first = graph(
        "123e4567-e89b-42d3-a456-426614174003",
        "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        false,
    );
    apply(&database.runtime(), first.clone())
        .await
        .expect("seed receipt should commit");

    let mut manifest_conflict = empty_graph(
        &first.manifest_id,
        "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
    );
    manifest_conflict.apply_now = first.apply_now;
    assert!(matches!(
        apply(&database.runtime(), manifest_conflict).await,
        Err(PortableConfigApplyError::ManifestConflict)
    ));

    let digest_conflict = empty_graph(
        "123e4567-e89b-42d3-a456-426614174004",
        &first.package_digest,
    );
    assert!(matches!(
        apply(&database.runtime(), digest_conflict).await,
        Err(PortableConfigApplyError::DigestConflict)
    ));
    assert_eq!(count(&database, "portable_config_import_receipt").await, 1);
    assert_eq!(count(&database, "provider").await, 1);
}

#[tokio::test]
async fn target_configuration_or_verifier_change_is_rejected_without_writes() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-apply-target-race.sqlite").await;
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174005",
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        false,
    );
    database
        .execute_sqlite_batch(
            "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode)
             VALUES (9991, 'preexisting', 'Preexisting', FALSE, NULL, 1, 1, 'QUEUE')",
        )
        .await
        .expect("target race fixture should insert");
    assert!(matches!(
        apply(&database.runtime(), graph).await,
        Err(PortableConfigApplyError::TargetChanged)
    ));
    assert_eq!(count(&database, "portable_config_import_receipt").await, 0);
    assert_eq!(count(&database, "provider").await, 1);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
async fn postgres17_target_configuration_change_is_rejected_without_writes() {
    let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
        .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r94_r95_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    let graph = graph(
        "123e4567-e89b-42d3-a456-426614174010",
        "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef",
        false,
    );
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, is_enabled, deleted_at,
                created_at, updated_at, provider_api_key_mode
            ) VALUES (
                9991, 'preexisting', 'Preexisting', FALSE, NULL, 1, 1, 'QUEUE'
            )",
        )
        .await;
    assert!(matches!(
        apply(&database.runtime(), graph).await,
        Err(PortableConfigApplyError::TargetChanged)
    ));
    assert_eq!(count(&database, "portable_config_import_receipt").await, 0);
    assert_eq!(count(&database, "provider").await, 1);
}

#[test]
fn apply_result_exposes_only_safe_receipt_data() {
    let receipt = PortableConfigImportReceipt {
        manifest_id: "123e4567-e89b-42d3-a456-426614174006".to_string(),
        package_digest: "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
            .to_string(),
        container_version: 1,
        resource_schema_version: 1,
        exported_at: 1,
        applied_at: 2,
        module_counts_json: serde_json::to_string(&SafeModuleSummary::empty()).unwrap(),
        apply_summary_json: serde_json::to_string(&empty_counts()).unwrap(),
    };
    assert!(receipt.safe_last_import().is_some());
}
