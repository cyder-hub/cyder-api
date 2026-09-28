//! Frozen, synthetic data on the committed 6e41abea, sixteen-migration source.
//! The candidate User migration consumes this fixture without changing its
//! original evidence, money, credential, or pricing columns.

#[path = "../home_usage_accounting/mod.rs"]
#[allow(dead_code)]
pub mod accounting;

use std::collections::BTreeMap;

use cyder_database::{
    TestDatabase, query_v2::QueryV2Repository, runtime::DatabaseBackendKind,
    statistics::StatisticsRepository, terminal_v18::TerminalRequestInputV18,
};
use serde_json::{Value, json};

use accounting::snapshot::{finance, rows};

pub const SOURCE_COMMIT: &str = "6e41abea0112437de2a111cef2bef4a39247eabf";
pub const SOURCE_TAIL: &str = "20260924140000";
pub const POSTGRES_DATABASE: &str = "cyder_user_foundation_test";

pub async fn seed(database: &TestDatabase) -> Vec<TerminalRequestInputV18> {
    let sources = accounting::seed(database).await;
    // Add a live, unspent Key with an ACL and an independently deleted Key
    // with history. Both have their own pre-migration account. The zero-grant
    // cycle deliberately has no money transaction.
    let sql = r#"
BEGIN;
INSERT INTO provider_credential(id,provider_id,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES (3,1,'upstream','u003',X'010203',X'040506',1,'fixture-key','fixture-hmac',TRUE,1,1,'API_KEY');
INSERT INTO manager_credential(singleton_id,password_verifier,credential_epoch,created_at,updated_at)
VALUES (1,'fixture-only-password-verifier','00000000-0000-0000-0000-000000000001',1,1);
INSERT INTO pricing_adjustment(id,model_id,name,factor_ppm,starts_at,ends_at,created_at)
VALUES (900,10,'future-fixture',1000000,9999999999999,10000000000000,1);
INSERT INTO api_key(id,current_version_id,current_name,revision,deleted_at,created_at,updated_at)
VALUES (60,61,'zhaoyi',1,20,1,20),(90,91,'chen',0,NULL,1,1);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,created_at)
VALUES (61,60,1,'zhaoyi',FALSE,'DENY',2,1,10,1),(91,90,1,'chen',TRUE,'ALLOW',120,3,100,1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at,revoked_at)
VALUES (62,60,NULL,'cyde','a062',1,20),
       (92,90,'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','cyde','b092',1,NULL);
INSERT INTO api_key_version_acl_rule(api_key_version_id,rule_order,is_enabled,effect,target_kind,model_id)
VALUES (91,1,TRUE,'ALLOW','MODEL',10);
INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at)
VALUES (80,60,'CNY','CLOSED',1,1,20,20),(91,90,'USD','OPEN',0,1,1,NULL);
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at)
VALUES (80,0,0,0,0,20),(91,0,3000000,0,0,1);
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at)
VALUES (92,91,'OPENING_GRANT',3000000,1);
INSERT INTO credit_replenishment_plan(id,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at)
VALUES (700,91,0,TRUE,100,1,1);
INSERT INTO credit_replenishment_plan_version(id,plan_id,version_no,schema_version,mode,amount_picos,cap_amount_picos,interval_kind,timezone,effective_from,created_at)
VALUES (701,700,1,1,'FIXED_GRANT',1000000,2000000,'DAILY','UTC',1,1);
INSERT INTO credit_replenishment_cycle(id,credit_account_id,plan_id,plan_version_id,local_cycle_key,scheduled_at,balance_before_picos,granted_amount_picos,created_at)
VALUES (702,91,700,701,'DAILY:1970-01-01',100,3000000,0,100);
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES (3001,'00000000-0000-0000-0000-000000003001',60,61,62,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','PRE_DISPATCH','not_visible',10,11,1,17,X'3333333333333333333333333333333333333333333333333333333333333333',X'4444444444444444444444444444444444444444444444444444444444444444');
INSERT INTO request_artifact(request_record_id,artifact_kind,capture_outcome,object_state,object_state_updated_at,manifest_schema_version,manifest_payload,manifest_sha256)
VALUES (1003,'DOWNSTREAM_REQUEST','FAILED','NOT_CREATED',1790128800010,4,'{}',X'44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a');
COMMIT;
"#;
    let sql = if database.backend() == DatabaseBackendKind::Postgres {
        sql.replace("X'", "'\\x")
    } else {
        sql.to_owned()
    };
    database.execute_batch(sql).await.unwrap();
    StatisticsRepository::start_full_rebuild(database, 1790300000000)
        .await
        .unwrap();
    StatisticsRepository::scan_rebuild_batch(database, 500, 1790300000000)
        .await
        .unwrap();
    for record_id in 1001..=1005 {
        QueryV2Repository::ensure_usd_projection(database, record_id, 1790300000001)
            .await
            .unwrap();
    }
    for item in StatisticsRepository::pending_items(database, 500)
        .await
        .unwrap()
    {
        StatisticsRepository::ingest_pending_item(database, &item, 1790300000001)
            .await
            .unwrap();
    }
    sources
}

pub fn markers(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    )
}

pub fn snapshot(database: &TestDatabase) -> Value {
    snapshot_with_owner(database, false)
}

pub fn snapshot_migrated(database: &TestDatabase) -> Value {
    snapshot_with_owner(database, true)
}

fn snapshot_with_owner(database: &TestDatabase, migrated: bool) -> Value {
    let hex = |column: &str| match database.backend() {
        DatabaseBackendKind::Sqlite => format!("lower(hex({column}))"),
        DatabaseBackendKind::Postgres => format!("encode({column},'hex')"),
    };
    let mut migration_markers = markers(database);
    if migrated {
        assert_eq!(migration_markers.pop().as_deref(), Some("20260926120000"));
    }
    let mut result = json!({
        "source_commit": SOURCE_COMMIT,
        "finance": finance(database),
        "markers": migration_markers,
    });
    let queries = [
        ("providers", "SELECT id || ':' || provider_key || ':' || current_version_id || ':' || revision AS value FROM provider ORDER BY id".to_owned()),
        ("provider_credentials", format!("SELECT id || ':' || provider_id || ':' || key_prefix || ':' || key_last4 || ':' || {} || ':' || secret_key_fingerprint || ':' || secret_hmac AS value FROM provider_credential ORDER BY id", hex("secret_ciphertext"))),
        ("models", "SELECT id || ':' || current_public_name || ':' || current_version_id || ':' || revision || ':' || COALESCE(CAST(deleted_at AS TEXT),'~') AS value FROM model ORDER BY id".to_owned()),
        ("manager_auth", "SELECT singleton_id || ':' || password_verifier || ':' || credential_epoch AS value FROM manager_credential ORDER BY singleton_id".to_owned()),
        ("pricing_adjustments", "SELECT id || ':' || model_id || ':' || factor_ppm || ':' || starts_at || ':' || ends_at AS value FROM pricing_adjustment ORDER BY id".to_owned()),
        ("rate_schedule_bindings", "SELECT rate_card_id || ':' || rate_card_version_id || ':' || schedule_id AS value FROM rate_card_schedule_ref ORDER BY rate_card_id,rate_card_version_id".to_owned()),
        ("keys", "SELECT id || ':' || current_name || ':' || current_version_id || ':' || revision || ':' || COALESCE(CAST(deleted_at AS TEXT),'~') AS value FROM api_key ORDER BY id".to_owned()),
        ("key_versions", "SELECT id || ':' || api_key_id || ':' || version_no || ':' || name || ':' || CASE WHEN is_enabled THEN '1' ELSE '0' END || ':' || default_action || ':' || COALESCE(CAST(rate_limit_rpm AS TEXT),'~') || ':' || COALESCE(CAST(max_concurrent_requests AS TEXT),'~') || ':' || COALESCE(CAST(quota_daily_requests AS TEXT),'~') AS value FROM api_key_version ORDER BY id".to_owned()),
        ("credentials", "SELECT id || ':' || api_key_id || ':' || COALESCE(api_key_hash,'~') || ':' || key_prefix || ':' || key_last4 || ':' || COALESCE(CAST(revoked_at AS TEXT),'~') AS value FROM api_key_credential ORDER BY id".to_owned()),
        ("acl", "SELECT api_key_version_id || ':' || rule_order || ':' || effect || ':' || target_kind || ':' || COALESCE(CAST(model_id AS TEXT),'~') AS value FROM api_key_version_acl_rule ORDER BY api_key_version_id,rule_order".to_owned()),
        ("ownership", if migrated { "SELECT k.id || ':' || k.current_name || ':' || a.id || ':' || a.status || ':' || a.currency_code AS value FROM api_key k JOIN credit_account a ON a.user_id=k.user_id ORDER BY k.id".to_owned() } else { "SELECT k.id || ':' || k.current_name || ':' || a.id || ':' || a.status || ':' || a.currency_code AS value FROM api_key k JOIN credit_account a ON a.api_key_id=k.id ORDER BY k.id".to_owned() }),
        ("plans", "SELECT id || ':' || credit_account_id || ':' || revision || ':' || CASE WHEN enabled THEN '1' ELSE '0' END || ':' || COALESCE(CAST(next_scheduled_at AS TEXT),'~') AS value FROM credit_replenishment_plan ORDER BY id".to_owned()),
        ("plan_versions", "SELECT id || ':' || plan_id || ':' || mode || ':' || amount_picos || ':' || COALESCE(CAST(cap_amount_picos AS TEXT),'~') || ':' || interval_kind || ':' || timezone AS value FROM credit_replenishment_plan_version ORDER BY id".to_owned()),
        ("cycles", "SELECT id || ':' || credit_account_id || ':' || plan_version_id || ':' || local_cycle_key || ':' || granted_amount_picos AS value FROM credit_replenishment_cycle ORDER BY id".to_owned()),
        ("request_key_refs", format!("SELECT record_id || ':' || api_key_id || ':' || api_key_version_id || ':' || api_key_credential_id || ':' || evidence_schema_version || ':' || {} || ':' || {} AS value FROM request_record ORDER BY record_id", hex("evidence_content_sha256"), hex("canonical_request_sha256"))),
        ("usage", "SELECT request_record_id || ':' || schema_version || ':' || request_count || ':' || known_token_lower_bound AS value FROM request_usage_fact ORDER BY request_record_id".to_owned()),
        ("artifacts", "SELECT request_record_id || ':' || artifact_kind || ':' || capture_outcome || ':' || object_state || ':' || manifest_payload AS value FROM request_artifact ORDER BY request_record_id,artifact_kind".to_owned()),
        ("statistics_lifetime", "SELECT request_count || ':' || success_count || ':' || error_count || ':' || uncached_input_sum || ':' || output_sum AS value FROM statistics_lifetime WHERE id=1".to_owned()),
        ("statistics_request_minute", "SELECT bucket_start_ms || ':' || scope_type || ':' || scope_id || ':' || api_key_id || ':' || request_count AS value FROM statistics_request_minute ORDER BY bucket_start_ms,scope_type,scope_id,api_key_id".to_owned()),
        ("statistics_usage_minute", "SELECT bucket_start_ms || ':' || scope_type || ':' || scope_id || ':' || api_key_id || ':' || policy || ':' || uncached_sum || ':' || output_sum AS value FROM statistics_usage_minute ORDER BY bucket_start_ms,scope_type,scope_id,api_key_id,policy".to_owned()),
        ("statistics_money_minute", "SELECT bucket_start_ms || ':' || scope_type || ':' || scope_id || ':' || api_key_id || ':' || policy || ':' || amount_kind || ':' || source_currency_code || ':' || source_known_picos || ':' || usd_known_picos AS value FROM statistics_money_minute ORDER BY bucket_start_ms,scope_type,scope_id,api_key_id,policy,amount_kind,source_currency_code".to_owned()),
        ("statistics_ingest", "SELECT request_record_id || ':' || family || ':' || amount_kind || ':' || status AS value FROM statistics_ingest_state ORDER BY request_record_id,family,amount_kind".to_owned()),
        ("usd", format!("SELECT request_record_id || ':' || amount_kind || ':' || source_coverage || ':' || COALESCE(CAST(usd_amount_picos AS TEXT),'~') || ':' || CASE WHEN amount_kind='VALUATION' THEN {} ELSE '~generated-ledger-id' END AS value FROM cost_usd_fact ORDER BY request_record_id,amount_kind", hex("canonical_sha256"))),
    ];
    for (name, query) in queries {
        let mut values = rows(database, &query);
        values.sort();
        result[name] = json!(values);
    }
    result
}

pub fn generated_evidence(database: &TestDatabase) -> Value {
    let hash = match database.backend() {
        DatabaseBackendKind::Sqlite => "lower(hex(canonical_sha256))",
        DatabaseBackendKind::Postgres => "encode(canonical_sha256,'hex')",
    };
    json!({
        "ledger_ids": rows(database, "SELECT id || ':' || credit_account_id || ':' || COALESCE(CAST(request_record_id AS TEXT),'~') AS value FROM credit_transaction ORDER BY id"),
        "wallet_usd_hashes": rows(database, &format!("SELECT request_record_id || ':' || {hash} AS value FROM cost_usd_fact WHERE amount_kind='WALLET_DEBIT' ORDER BY request_record_id")),
    })
}

/// Diagnose the exact set of Key roots that the candidate migration must
/// reject before any DDL or financial write. This is a fixture oracle, not
/// the production migration preflight.
pub fn name_issues(database: &TestDatabase) -> Vec<String> {
    let keys = rows(
        database,
        "SELECT id || ':' || current_name AS value FROM api_key ORDER BY id",
    );
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut issues = Vec::new();
    for key in keys {
        let (id, name) = key.split_once(':').unwrap();
        if name.is_empty()
            || name.len() > 64
            || !name.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-'
            })
        {
            issues.push(format!("{id}:invalid username"));
        }
        by_name
            .entry(name.to_owned())
            .or_default()
            .push(id.to_owned());
    }
    for ids in by_name.into_values().filter(|ids| ids.len() > 1) {
        for id in ids {
            issues.push(format!("{id}:duplicate username"));
        }
    }
    issues.sort();
    issues
}

pub fn ownership_issues(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT k.id || ':missing account' AS value FROM api_key k LEFT JOIN credit_account a ON a.api_key_id=k.id WHERE a.id IS NULL ORDER BY k.id",
    )
}
