use std::collections::BTreeSet;

use cyder_domain::portable_config::{ActivationState, SafeInsertSummary, SafeModuleSummary};
use diesel::{QueryableByName, sql_types::BigInt};

use super::{
    CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, ConfigurationTableCount,
    PortableConfigApplyError, PortableConfigApplyGraph, PortableConfigApplyOutcome,
    PortableConfigApplyProvider, PortableConfigImportReceipt, PortableConfigReceiptSummaryV1,
    PortableConfigRepository, PortableConfigSnapshot, apply, clear_apply_failpoint,
    set_apply_failpoint,
};
use crate::{
    TestDatabase,
    runtime::{DatabaseBackendKind, DatabaseWorkload, RuntimeConnection},
};

fn summaries(provider_count: u64) -> (SafeModuleSummary, SafeInsertSummary) {
    (
        SafeModuleSummary {
            providers: provider_count,
            ..SafeModuleSummary::empty()
        },
        SafeInsertSummary {
            providers: provider_count,
            sources: 0,
            provider_credentials: 0,
            physical_models: 0,
            source_bindings: 0,
            logical_models: 0,
            patch_variants: 0,
            patch_rules: 0,
            rate_cards: 0,
            rate_versions: 0,
            price_bands: 0,
            price_items: 0,
            time_windows: 0,
            model_rate_card_bindings: 0,
            pricing_adjustments: 0,
            api_keys: 0,
            skipped_existing: 0,
            skipped_expired: 0,
        },
    )
}

fn graph(manifest_id: &str, digest: &str) -> PortableConfigApplyGraph {
    let (modules, counts) = summaries(1);
    PortableConfigApplyGraph {
        manifest_id: manifest_id.to_string(),
        package_digest: digest.to_string(),
        source_resource_schema_version: 2,
        exported_at: 50,
        apply_now: 100,
        providers: vec![PortableConfigApplyProvider {
            id: 10_001,
            version_id: 10_002,
            provider_key: "portable-provider".to_string(),
            name: "Portable Provider".to_string(),
            is_enabled: true,
            credential_selection_mode: "QUEUE".to_string(),
            default_source_id: None,
            balance_query_config_json: None,
            created_at: 100,
        }],
        provider_credentials: Vec::new(),
        sources: Vec::new(),
        physical_models: Vec::new(),
        source_bindings: Vec::new(),
        logical_models: Vec::new(),
        patch_variants: Vec::new(),
        rate_cards: Vec::new(),
        rate_versions: Vec::new(),
        pricing_adjustments: Vec::new(),
        api_keys: Vec::new(),
        target_configuration_tables: CONFIGURATION_REGISTRY_TABLES
            .iter()
            .map(|table| ((*table).to_string(), 0))
            .collect(),
        target_key_verifiers: BTreeSet::new(),
        counts,
        source_module_summary: modules,
    }
}

#[test]
fn receipt_is_typed_canonical_bounded_and_hash_verified() {
    let (modules, inserted) = summaries(1);
    let receipt = PortableConfigImportReceipt::try_new(
        "123e4567-e89b-42d3-a456-426614174001".to_string(),
        [0x11; 32],
        2,
        50,
        100,
        PortableConfigReceiptSummaryV1 { modules, inserted },
    )
    .expect("valid receipt");
    let safe = receipt.safe_last_import().expect("verified receipt");
    assert_eq!(safe.resource_schema_version, 2);
    assert_eq!(safe.modules.providers, 1);

    let (modules, inserted) = summaries(1);
    assert!(
        PortableConfigImportReceipt::try_new(
            "123e4567-e89b-42d3-a456-426614174002".to_string(),
            [0x22; 32],
            1,
            50,
            100,
            PortableConfigReceiptSummaryV1 { modules, inserted },
        )
        .is_err(),
        "the repository must reject new Resource V1 receipts"
    );

    let mut tampered = receipt;
    tampered.summary_payload.push(' ');
    assert!(tampered.safe_last_import().is_none());
}

#[test]
fn r97_no_receipt_status_does_not_treat_nonempty_configuration_as_importable() {
    let eligibility = ConfigurationEligibilitySnapshot {
        tables: CONFIGURATION_REGISTRY_TABLES
            .iter()
            .map(|table| ConfigurationTableCount {
                table: (*table).to_string(),
                count: u64::from(*table == "provider"),
            })
            .collect(),
        key_verifiers: BTreeSet::new(),
    };
    let status =
        PortableConfigRepository::status_projection(&eligibility, None, ActivationState::NoImport);
    assert_eq!(status.activation_state, ActivationState::NoImport);
    assert_eq!(
        status.configuration_target_eligibility,
        cyder_domain::portable_config::ConfigurationTargetEligibility::NonEmpty
    );
    assert!(status.last_import.is_none());
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

async fn count(database: &TestDatabase, table: &str) -> i64 {
    let table = table.to_string();
    database
        .runtime()
        .run(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let query = diesel::sql_query(format!("SELECT COUNT(*) AS count FROM {table}"));
                let row = match connection {
                    RuntimeConnection::Sqlite(connection) => {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(query, &mut **connection)
                            .await
                    }
                    RuntimeConnection::Postgres(connection) => {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(query, &mut **connection)
                            .await
                    }
                }
                .map_err(crate::error::PersistenceError::from)?;
                Ok(row.count)
            })
        })
        .await
        .expect("count query")
}

async fn assert_all_apply_failpoints_roll_back(database: &TestDatabase) {
    const FAILPOINTS: [&str; 10] = [
        "providers",
        "sources",
        "provider_credentials",
        "rate_cards",
        "physical_models",
        "logical_models",
        "patch_variants",
        "pricing_adjustments",
        "api_keys",
        "receipt",
    ];

    for (index, failpoint) in FAILPOINTS.into_iter().enumerate() {
        set_apply_failpoint(failpoint);
        let result = apply(
            &database.runtime(),
            graph(
                &format!("123e4567-e89b-42d3-a456-{index:012}"),
                &format!("{0:064x}", index + 1),
            ),
        )
        .await;
        clear_apply_failpoint();
        assert!(matches!(
            result,
            Err(PortableConfigApplyError::InjectedFailure(stage)) if stage == failpoint
        ));
        for table in CONFIGURATION_REGISTRY_TABLES {
            assert_eq!(
                count(database, table).await,
                0,
                "{failpoint} must roll back {table}"
            );
        }
        assert_eq!(
            count(database, "portable_config_import_receipt").await,
            0,
            "{failpoint} must roll back the receipt"
        );
    }

    set_apply_failpoint("commit");
    let result = apply(
        &database.runtime(),
        graph(
            "123e4567-e89b-42d3-a456-426614174010",
            "1010101010101010101010101010101010101010101010101010101010101010",
        ),
    )
    .await;
    clear_apply_failpoint();
    assert!(matches!(
        result,
        Err(PortableConfigApplyError::InjectedFailure(stage)) if stage == "commit"
    ));
    assert_eq!(count(database, "provider").await, 0);
    assert_eq!(count(database, "portable_config_import_receipt").await, 0);
}

async fn assert_receipt_replay_conflicts_and_corruption(database: &TestDatabase) {
    let mut first_graph = graph(
        "123e4567-e89b-42d3-a456-426614174002",
        "2222222222222222222222222222222222222222222222222222222222222222",
    );
    first_graph.providers[0].balance_query_config_json = Some(
        r#"{"url":"https://balance.example.test/account?scope=current","auth_type":"GEMINI_API_KEY","currency":"AUD","use_proxy":false,"expression":"num(\"/balance\")"}"#
            .to_string(),
    );
    let first = apply(&database.runtime(), first_graph.clone())
        .await
        .expect("first apply");
    assert_eq!(first.outcome, PortableConfigApplyOutcome::Applied);
    let snapshot = PortableConfigSnapshot::load(&database.runtime(), 100)
        .await
        .expect("applied Provider balance config should be readable from the root snapshot");
    let config = snapshot.providers[0]
        .balance_query_config
        .as_ref()
        .expect("balance config should persist");
    assert_eq!(config.currency.as_str(), "AUD");
    assert_eq!(
        config.url,
        "https://balance.example.test/account?scope=current"
    );
    assert_eq!(count(database, "provider_version").await, 1);
    let retry = apply(&database.runtime(), first_graph)
        .await
        .expect("exact retry on nonempty target");
    assert_eq!(retry.outcome, PortableConfigApplyOutcome::AlreadyApplied);

    let manifest_conflict = apply(
        &database.runtime(),
        graph(
            "123e4567-e89b-42d3-a456-426614174002",
            "3333333333333333333333333333333333333333333333333333333333333333",
        ),
    )
    .await;
    assert!(matches!(
        manifest_conflict,
        Err(PortableConfigApplyError::ManifestConflict)
    ));

    let digest_conflict = apply(
        &database.runtime(),
        graph(
            "123e4567-e89b-42d3-a456-426614174003",
            "2222222222222222222222222222222222222222222222222222222222222222",
        ),
    )
    .await;
    assert!(matches!(
        digest_conflict,
        Err(PortableConfigApplyError::DigestConflict)
    ));

    let corruption_fixture = match database.runtime().backend() {
        DatabaseBackendKind::Sqlite => {
            "DROP TRIGGER trg_immutable_portable_receipt_update; \
             UPDATE portable_config_import_receipt SET summary_payload = summary_payload || ' ';"
        }
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER trg_immutable_portable_receipt ON portable_config_import_receipt; \
             UPDATE portable_config_import_receipt SET summary_payload = summary_payload || ' ';"
        }
    };
    database
        .execute_unbounded_fixture_batch(corruption_fixture)
        .await;
    assert!(
        PortableConfigRepository::last_receipt(&database.runtime())
            .await
            .is_err(),
        "a receipt whose canonical payload no longer matches its hash must fail closed"
    );
}

#[tokio::test]
async fn r99_portable_recovery_sqlite_receipt_conflicts_and_all_failpoints() {
    let rollback = TestDatabase::new_sqlite_default("r99-portable-all-failpoints.sqlite").await;
    assert_all_apply_failpoints_roll_back(&rollback).await;

    let receipt = TestDatabase::new_sqlite_default("r99-portable-receipt-contract.sqlite").await;
    assert_receipt_replay_conflicts_and_corruption(&receipt).await;
}

#[tokio::test]
async fn portable_apply_rejects_invalid_provider_balance_config_before_writes() {
    let database = TestDatabase::new_sqlite_default("portable-invalid-balance-config.sqlite").await;
    let mut invalid = graph(
        "123e4567-e89b-42d3-a456-426614174099",
        "9999999999999999999999999999999999999999999999999999999999999999",
    );
    invalid.providers[0].balance_query_config_json = Some(
        r#"{"url":"file:///secret","auth_type":"BEARER_API_KEY","currency":"USD","use_proxy":false,"expression":"num(\"/balance\")"}"#
            .to_string(),
    );
    assert!(matches!(
        apply(&database.runtime(), invalid).await,
        Err(PortableConfigApplyError::GraphInvalid)
    ));
    assert_eq!(count(&database, "provider").await, 0);
    assert_eq!(count(&database, "provider_version").await, 0);
    assert_eq!(count(&database, "portable_config_import_receipt").await, 0);
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn r99_portable_recovery_postgres17_receipt_conflicts_and_all_failpoints() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let rollback = TestDatabase::new_postgres(&database_url).await;
    assert_all_apply_failpoints_roll_back(&rollback).await;
    drop(rollback);

    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let receipt = TestDatabase::new_postgres(&database_url).await;
    assert_receipt_replay_conflicts_and_corruption(&receipt).await;
}
