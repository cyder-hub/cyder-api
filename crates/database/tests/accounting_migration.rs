#[path = "fixtures/home_usage_accounting/mod.rs"]
#[allow(dead_code)]
mod fixture;
#[path = "fixtures/accounting_transition/mod.rs"]
mod transition;

use cyder_database::{
    TestDatabase,
    catalog_v2::{
        CatalogV2PersistenceError,
        accounting_historical::SourceAccountingRepository as CatalogV2Repository,
    },
    terminal_v18::{TerminalPersistOutcomeV18, TerminalStoreV18},
};
use cyder_domain::{
    cost::accounting::{AccountingMode, RetainedAccountingPolicy},
    model::{
        BillingScene,
        accounting_historical::{
            ModelAccountingProfileDraft, ModelAccountingProfileMutationPlan,
            ModelAccountingProfileRoot, ModelAccountingProfileVersion,
            VersionedModelAccountingProfile,
        },
    },
};
use fixture::snapshot::{finance, ledger_ids, rows};
use serde_json::Value;

fn profiles(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT p.id || ':' || p.current_version_id || ':' || p.revision || ':' || p.updated_at || ':' || v.id || ':' || v.version_no || ':' || v.billing_mode || ':' || COALESCE(CAST(v.rate_card_id AS TEXT),'~') || ':' || v.created_at AS value FROM model_billing_profile p JOIN model_billing_profile_version v ON v.profile_id=p.id ORDER BY p.id,v.id",
    )
}

fn markers(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    )
}

async fn rejected(database: &TestDatabase, sql: impl Into<String>) {
    let sql = sql.into();
    assert!(
        database.execute_batch(sql.clone()).await.is_err(),
        "unexpectedly accepted: {sql}"
    );
}

async fn assert_empty(database: &TestDatabase) {
    assert_eq!(markers(database).len(), 13);
    assert!(transition::apply(database, false).unwrap());
    assert_eq!(markers(database).len(), 14);
    assert_eq!(markers(database).last().unwrap(), transition::VERSION);
    assert!(profiles(database).is_empty());
    assert!(!transition::apply(database, false).unwrap());
    assert!(
        CatalogV2Repository::list_accounting_profiles(database, None)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn assert_retention(database: &TestDatabase) {
    let inputs = fixture::seed(database).await;
    // Invalid-to-dispatch legacy metered profiles remain unbound. Conversely,
    // a free profile's existing card is retained for its new cost-only policy.
    database.execute_batch("BEGIN; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(26,1,27,'unbound-metered',0,1,1),(28,1,29,'bound-free',0,1,1); INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(27,26,1,1,'unbound-metered','unbound-metered',TRUE,TRUE,1),(29,28,1,1,'bound-free','bound-free',TRUE,TRUE,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(27,'CONVERSATION'),(29,'CONVERSATION'); INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(98,26,'CONVERSATION',99,0,1,1),(100,28,'CONVERSATION',101,0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(99,98,26,1,'METERED',NULL,1),(101,100,28,1,'FREE',100,1); COMMIT;").await.unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/home_usage_accounting/finance.json")).unwrap();
    let expected_canonical: Value = serde_json::from_str(include_str!(
        "fixtures/home_usage_accounting/canonical.json"
    ))
    .unwrap();
    assert_eq!(finance(database), expected);
    assert_eq!(fixture::canonical_snapshot(&inputs), expected_canonical);
    let old_profiles = profiles(database);
    let old_markers = markers(database);
    let old_ledger = ledger_ids(database);
    // The injected failure happens after every ALTER and profile append. DDL,
    // current pointers, money and the migration marker must all roll back.
    assert!(transition::apply(database, true).is_err());
    assert_eq!(profiles(database), old_profiles);
    assert_eq!(markers(database), old_markers);
    assert_eq!(finance(database), expected);
    assert_eq!(ledger_ids(database), old_ledger);
    assert!(transition::apply(database, false).unwrap());
    assert_eq!(finance(database), expected);
    assert_eq!(ledger_ids(database), old_ledger);
    let mappings = [
        (30, 31, AccountingMode::WalletAndCost, Some(100)),
        (32, 33, AccountingMode::CostOnly, None),
        (40, 41, AccountingMode::WalletAndCost, Some(600)),
        (42, 43, AccountingMode::WalletAndCost, Some(400)),
        (98, 99, AccountingMode::WalletAndCost, None),
        (100, 101, AccountingMode::CostOnly, Some(100)),
    ];
    for (id, old_id, mode, card) in mappings {
        let current = CatalogV2Repository::get_accounting_profile(database, id)
            .await
            .unwrap();
        assert_eq!(current.root.revision, 1);
        assert_eq!(current.current.version_no, 2);
        assert_eq!(current.current.accounting_mode, mode);
        assert_eq!(current.current.rate_card_id, card);
        assert_ne!(current.current.id, old_id);
        assert!(current.current.created_at >= 1);
        assert_eq!(current.has_required_binding(), id != 98);
        let old = CatalogV2Repository::get_accounting_profile_version(database, id, old_id)
            .await
            .unwrap();
        assert_eq!(old.version_no, 1);
        assert_eq!(old.created_at, 1);
        assert_eq!(old.rate_card_id, card);
        assert_eq!(
            old.policy,
            if id == 32 || id == 100 {
                RetainedAccountingPolicy::LegacyFree
            } else {
                RetainedAccountingPolicy::LegacyMetered
            }
        );
    }
    // Deleted model 20 still has its profile upgraded; history still points to 41.
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(database, None)
            .await
            .unwrap()
            .len(),
        6
    );
    assert_eq!(
        CatalogV2Repository::list_accounting_profiles(database, Some(20))
            .await
            .unwrap()
            .len(),
        1
    );
    let upgraded = profiles(database);
    assert!(!transition::apply(database, false).unwrap());
    assert_eq!(profiles(database), upgraded);
    assert_eq!(markers(database).len(), 14);
    for input in inputs {
        assert_eq!(
            TerminalStoreV18::persist(database, input).await.unwrap(),
            TerminalPersistOutcomeV18::Existing
        );
    }
    assert_eq!(finance(database), expected);
    assert_eq!(ledger_ids(database), old_ledger);
    assert_repository(database).await;
    assert_graph_constraints(database).await;
    // Relational rejection tests must never charge the existing wallet.
    assert_eq!(finance(database)["accounts"], expected["accounts"]);
    assert_eq!(ledger_ids(database), old_ledger);
}

async fn assert_overflow_rollback(database: &TestDatabase) {
    fixture::seed(database).await;
    database
        .execute_batch("UPDATE model_billing_profile SET revision=9223372036854775807 WHERE id=30")
        .await
        .unwrap();
    let before = finance(database);
    let before_profiles = profiles(database);
    let before_markers = markers(database);
    assert!(transition::apply(database, false).is_err());
    assert_eq!(finance(database), before);
    assert_eq!(profiles(database), before_profiles);
    assert_eq!(markers(database), before_markers);
}

async fn assert_repository(database: &TestDatabase) {
    database.execute_batch("BEGIN; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(24,1,25,'accounting-model',0,1,1); INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(25,24,1,1,'accounting-model','accounting-upstream',TRUE,TRUE,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(25,'CONVERSATION'); COMMIT;").await.unwrap();
    let initial = VersionedModelAccountingProfile {
        root: ModelAccountingProfileRoot {
            id: 90,
            model_id: 24,
            scene: BillingScene::Conversation,
            current_version_id: 91,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        current: ModelAccountingProfileVersion {
            id: 91,
            profile_id: 90,
            model_id: 24,
            version_no: 1,
            accounting_mode: AccountingMode::CostOnly,
            rate_card_id: None,
            created_at: 1,
        },
    };
    CatalogV2Repository::insert_accounting_profile(database, initial.clone())
        .await
        .unwrap();
    let mut current = CatalogV2Repository::get_accounting_profile(database, 90)
        .await
        .unwrap();
    assert_eq!(current, initial);
    for (ordinal, mode) in [
        AccountingMode::ValuationOnly,
        AccountingMode::WalletOnly,
        AccountingMode::WalletAndCost,
        AccountingMode::CostOnly,
    ]
    .into_iter()
    .enumerate()
    {
        let now = 10 + ordinal as i64;
        let id = 92 + ordinal as i64;
        let plan = current
            .plan_update(
                current.root.revision,
                id,
                now,
                ModelAccountingProfileDraft {
                    accounting_mode: mode,
                    rate_card_id: Some(100),
                },
            )
            .unwrap();
        assert_eq!(
            CatalogV2Repository::commit_accounting_profile(database, plan.clone(), now)
                .await
                .unwrap(),
            Some(id)
        );
        assert!(matches!(
            CatalogV2Repository::commit_accounting_profile(database, plan, now).await,
            Err(CatalogV2PersistenceError::RevisionConflict)
        ));
        current = CatalogV2Repository::get_accounting_profile(database, 90)
            .await
            .unwrap();
        assert_eq!(current.current.accounting_mode, mode);
        assert_eq!(current.root.revision, ordinal as i64 + 1);
    }
    let noop = current
        .plan_update(
            current.root.revision,
            96,
            20,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(100),
            },
        )
        .unwrap();
    assert_eq!(
        CatalogV2Repository::commit_accounting_profile(database, noop, 20)
            .await
            .unwrap(),
        None
    );
    let mut forged = current
        .plan_update(
            current.root.revision,
            96,
            20,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::WalletOnly,
                rate_card_id: Some(100),
            },
        )
        .unwrap();
    if let ModelAccountingProfileMutationPlan::AppendVersion { new_revision, .. } = &mut forged {
        *new_revision += 1;
    }
    assert!(matches!(
        CatalogV2Repository::commit_accounting_profile(database, forged, 20).await,
        Err(CatalogV2PersistenceError::Inconsistent)
    ));
    // A scene mismatch fails after the root CAS; its transaction must restore it.
    let wrong_scene = current
        .plan_update(
            current.root.revision,
            96,
            20,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::CostOnly,
                rate_card_id: Some(600),
            },
        )
        .unwrap();
    assert!(
        CatalogV2Repository::commit_accounting_profile(database, wrong_scene, 20)
            .await
            .is_err()
    );
    assert_eq!(
        CatalogV2Repository::get_accounting_profile(database, 90)
            .await
            .unwrap(),
        current
    );
    assert_eq!(
        CatalogV2Repository::get_accounting_profile_version(database, 90, 91)
            .await
            .unwrap()
            .policy,
        RetainedAccountingPolicy::Current(AccountingMode::CostOnly)
    );
    assert!(
        CatalogV2Repository::get_accounting_profile_version(database, 32, 91)
            .await
            .is_err()
    );
    rejected(database,"INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at) VALUES(97,90,24,6,'UNCLASSIFIED',20)").await;
    rejected(
        database,
        "UPDATE model_billing_profile_version SET billing_mode='WALLET_ONLY' WHERE id=91",
    )
    .await;
    rejected(
        database,
        "DELETE FROM model_billing_profile_version WHERE id=91",
    )
    .await;
}

// Synthetic relational rows isolate SQL guards; canonical/finance retention
// above uses actual V18 inputs. Real V19 writer coverage belongs to task 7.
async fn clone_request(database: &TestDatabase, source: i64, id: i64) {
    let digest = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => format!("X'{id:064x}'"),
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            format!("decode('{id:064x}','hex')")
        }
    };
    database.execute_batch(format!("INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT {id},'00000000-0000-0000-0000-{id:012}',api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,19,evidence_content_sha256,{digest} FROM request_record WHERE record_id={source}")).await.unwrap();
    database.execute_batch(format!("INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) SELECT {id},e.component_ordinal,e.component_role,e.billing_scene,e.provider_id,e.provider_version_id,e.model_id,e.model_version_id,e.public_name,e.upstream_model_name,e.billing_profile_id,p.current_version_id,e.producer_profile,e.usage_finality FROM request_execution_component e JOIN model_billing_profile p ON p.id=e.billing_profile_id WHERE e.request_record_id={source}")).await.unwrap();
}

async fn assert_graph_constraints(database: &TestDatabase) {
    clone_request(database, 1002, 19001).await;
    clone_request(database, 1004, 19002).await;
    for schema in [4, 5, 7] {
        rejected(database,format!("INSERT INTO cost_fact SELECT 19001,{schema},status,pricing_at,input_fingerprint,canonical_sha256,created_at FROM cost_fact WHERE request_record_id=1004")).await;
    }
    for id in [19001, 19002] {
        database.execute_batch(format!("INSERT INTO cost_fact SELECT {id},6,status,pricing_at,input_fingerprint,canonical_sha256,created_at FROM cost_fact WHERE request_record_id=1004")).await.unwrap();
    }
    let component = |mode: &str, status: &str| {
        format!(
            "INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene) VALUES(19001,1,'{status}','{mode}','CONVERSATION')"
        )
    };
    for mode in ["FREE", "METERED", "WALLET_ONLY", "UNCLASSIFIED"] {
        rejected(database, component(mode, "UNRATED")).await;
    }
    rejected(database, component("COST_ONLY", "FREE")).await;
    database
        .execute_batch(component("COST_ONLY", "UNRATED"))
        .await
        .unwrap();
    let priced_component = "INSERT INTO cost_component SELECT 19002,component_ordinal,status,'WALLET_AND_COST',billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,pricing_adjustment_id,adjustment_factor_ppm FROM cost_component WHERE request_record_id=1004";
    rejected(
        database,
        priced_component.replace(
            "rate_card_id,rate_card_version_id,price_profile",
            "100,102,price_profile",
        ),
    )
    .await;
    rejected(
        database,
        priced_component.replace(
            "currency_code,known_subtotal_picos",
            "'EUR',known_subtotal_picos",
        ),
    )
    .await;
    database.execute_batch(priced_component).await.unwrap();
    database.execute_batch("INSERT INTO cost_component_schedule_ref SELECT 19002,component_ordinal,rate_card_id,rate_card_version_id,schedule_id,schedule_version_id,schedule_sha256,matched FROM cost_component_schedule_ref WHERE request_record_id=1004").await.unwrap();
    let settlement = |id, schema| {
        format!(
            "INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at) SELECT {id},{schema},api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at FROM credit_settlement WHERE request_record_id=1004"
        )
    };
    rejected(database, settlement(19001, 3)).await;
    rejected(database, settlement(19002, 2)).await;
    rejected(database, settlement(19002, 4)).await;
    rejected(
        database,
        settlement(19002, 3).replace(
            "SELECT 19002,3,api_key_id,credit_account_id",
            "SELECT 19002,3,999,credit_account_id",
        ),
    )
    .await;
    rejected(
        database,
        settlement(19002, 3).replace(
            "SELECT 19002,3,api_key_id,credit_account_id,status,account_currency_code",
            "SELECT 19002,3,api_key_id,credit_account_id,status,'EUR'",
        ),
    )
    .await;
    database.execute_batch(settlement(19002, 3)).await.unwrap();
    let settled_component = "INSERT INTO credit_settlement_component SELECT 19002,component_ordinal,source_currency_code,source_amount_picos,fx_kind,fx_rate_fact_id,fx_numerator,fx_denominator,account_currency_code,converted_amount_picos,issue_code FROM credit_settlement_component WHERE request_record_id=1004";
    rejected(
        database,
        settled_component.replace("source_amount_picos,fx_kind", "999,fx_kind"),
    )
    .await;
    rejected(
        database,
        settled_component.replace(
            "source_currency_code,source_amount_picos",
            "'EUR',source_amount_picos",
        ),
    )
    .await;
    database.execute_batch(settled_component).await.unwrap();
    database.execute_batch("INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source) VALUES(19002,1,0,'REQUEST_COUNT',1,1,100,100,'FLAT')").await.unwrap();
    database.execute_batch("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code) VALUES(19001,1,0,'PRICE_UNAVAILABLE')").await.unwrap();
    for (table, predicate) in [
        ("request_record", "record_id=19002"),
        ("cost_fact", "request_record_id=19002"),
        ("cost_component", "request_record_id=19002"),
        ("cost_line", "request_record_id=19002"),
        ("cost_issue", "request_record_id=19001"),
        ("credit_settlement", "request_record_id=19002"),
        ("credit_settlement_component", "request_record_id=19002"),
    ] {
        let column = if table == "request_record" {
            "record_id"
        } else {
            "request_record_id"
        };
        rejected(
            database,
            format!("UPDATE {table} SET {column}={column} WHERE {predicate}"),
        )
        .await;
        rejected(database, format!("DELETE FROM {table} WHERE {predicate}")).await;
    }
}

#[tokio::test]
async fn sqlite_empty_accounting_candidate_is_idempotent() {
    assert_empty(&transition::sqlite_database("accounting-empty.sqlite").await).await;
}

#[tokio::test]
async fn sqlite_accounting_upgrade_preserves_finance_and_validates_new_graphs() {
    assert_retention(&transition::sqlite_database("accounting-retained.sqlite").await).await;
}

#[tokio::test]
async fn sqlite_accounting_revision_overflow_rolls_back_without_financial_changes() {
    assert_overflow_rollback(&transition::sqlite_database("accounting-overflow.sqlite").await)
        .await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_accounting_migration_test"]
async fn postgres17_accounting_upgrade_preserves_finance_and_validates_new_graphs() {
    let url = fixture::dedicated_postgres_url(transition::POSTGRES_DATABASE);
    let empty = transition::postgres_database(&url).await;
    assert_empty(&empty).await;
    empty.runtime().close_and_drain().await;
    let retained = transition::postgres_database(&url).await;
    assert_retention(&retained).await;
    retained.runtime().close_and_drain().await;
    let overflow = transition::postgres_database(&url).await;
    assert_overflow_rollback(&overflow).await;
}
