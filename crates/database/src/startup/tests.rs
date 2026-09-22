use std::time::Duration;

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use crate::DatabaseInitError;

use super::StartupDatabaseConnection;

#[derive(QueryableByName)]
struct TextValue {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct IntegerValue {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

const SQLITE_R103_BASELINE: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-16-090000_r101_channel_baseline/up.sql");
const SQLITE_R103_POLICY: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-18-090000_r103_channel_policy/up.sql");
const SQLITE_R102_IMAGE: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-19-090000_r102_image_capability/up.sql");
const SQLITE_RATE_CARD_ROOT: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-20-090000_rate_card_root_binding/up.sql");
const SQLITE_R106_R108_CHANNELS: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-20-100000_r106_r108_channels/up.sql");
const SQLITE_R103_AUTH_DATA: &str =
    include_str!("../../tests/fixtures/r10_migration/sqlite_auth_data.sql");
const POSTGRES_R103_BASELINE: &str =
    include_str!("../../migrations/postgres_r102/2026-09-16-090000_r101_channel_baseline/up.sql");
const POSTGRES_R103_POLICY: &str =
    include_str!("../../migrations/postgres_r102/2026-09-18-090000_r103_channel_policy/up.sql");
const POSTGRES_R102_IMAGE: &str =
    include_str!("../../migrations/postgres_r102/2026-09-19-090000_r102_image_capability/up.sql");
const POSTGRES_RATE_CARD_ROOT: &str =
    include_str!("../../migrations/postgres_r102/2026-09-20-090000_rate_card_root_binding/up.sql");
const POSTGRES_R106_R108_CHANNELS: &str =
    include_str!("../../migrations/postgres_r102/2026-09-20-100000_r106_r108_channels/up.sql");
const POSTGRES_R103_AUTH_DATA: &str =
    include_str!("../../tests/fixtures/r10_migration/postgres_auth_data.sql");
const R101_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000');";
const R103_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000');";
const PRE_R106_R108_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000');";
const PRE_R104_R107_MARKER: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000'),('20260920100000');";

const SQLITE_R106_R108_RETAINED_GRAPH: &str = r#"
BEGIN;
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
VALUES(81001,81002,'retained-provider','Retained Provider',7,1000,2000);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
VALUES(81002,81001,1,'Retained Provider',1,'QUEUE',1000,'OPENAI',2,'{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"responses","disabled_apis":[]}}');
INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES(81003,81001,'retained provider key','sk-retained','1003',X'0102',X'0304',1,'retained-fingerprint','retained-hmac',1,1000,1000,'API_KEY');
INSERT INTO api_key(id,current_version_id,current_name,description,revision,created_at,updated_at)
VALUES(82001,82002,'retained downstream key','retained',3,1000,2000);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
VALUES(82002,82001,1,'retained downstream key',1,'ALLOW',1000);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at)
VALUES(82003,82001,'retained-api-key-hash','cy-retained','2003',X'0506',X'0708',1,'retained-api-fingerprint',1000);
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES(83001,'00000000-0000-4000-8000-000000008301',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',1000,1010,10,17,zeroblob(32),X'0101010101010101010101010101010101010101010101010101010101010101');
INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
VALUES(83001,81001,81002,'OPENAI','responses','RESPONSES',3,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',0,37);
COMMIT;
"#;

const POSTGRES_R106_R108_RETAINED_GRAPH: &str = r#"
BEGIN;
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
VALUES(81001,81002,'retained-provider','Retained Provider',7,1000,2000);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
VALUES(81002,81001,1,'Retained Provider',TRUE,'QUEUE',1000,'OPENAI',2,'{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"responses","disabled_apis":[]}}');
INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
VALUES(81003,81001,'retained provider key','sk-retained','1003',decode('0102','hex'),decode('0304','hex'),1,'retained-fingerprint','retained-hmac',TRUE,1000,1000,'API_KEY');
INSERT INTO api_key(id,current_version_id,current_name,description,revision,created_at,updated_at)
VALUES(82001,82002,'retained downstream key','retained',3,1000,2000);
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
VALUES(82002,82001,1,'retained downstream key',TRUE,'ALLOW',1000);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at)
VALUES(82003,82001,'retained-api-key-hash','cy-retained','2003',decode('0506','hex'),decode('0708','hex'),1,'retained-api-fingerprint',1000);
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES(83001,'00000000-0000-4000-8000-000000008301',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',1000,1010,10,17,decode(repeat('00',32),'hex'),decode(repeat('01',32),'hex'));
INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
VALUES(83001,81001,81002,'OPENAI','responses','RESPONSES',3,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',FALSE,37);
COMMIT;
"#;

fn install_postgres_pre_r106_r108(db_url: &str) -> PgConnection {
    let mut fixture = PgConnection::establish(db_url).expect("PostgreSQL fixture should connect");
    fixture
        .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
        .expect("PostgreSQL fixture schema should reset");
    for sql in [
        POSTGRES_R103_BASELINE,
        POSTGRES_R103_POLICY,
        POSTGRES_R102_IMAGE,
        POSTGRES_RATE_CARD_ROOT,
        PRE_R106_R108_MARKER,
    ] {
        fixture
            .batch_execute(sql)
            .expect("PostgreSQL current-prefix fixture should install");
    }
    fixture
}
const SQLITE_R103_RETAINED_GRAPH: &str = r#"
BEGIN;
INSERT INTO provider_credential(
    id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,
    secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,
    updated_at,credential_form
) VALUES(50002,50101,'retained credential','sk-test','1234',X'0102',X'0304',1,
    'retained-fingerprint','retained-hmac',1,1000,1000,'API_KEY');

INSERT INTO model(
    id,provider_id,current_version_id,current_public_name,model_kind,billing_mode,
    current_rate_card_id,revision,created_at,updated_at
) VALUES(70001,50101,70002,'retained-model','CHAT','METERED',NULL,4,1000,2000);
INSERT INTO model_version(
    id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,
    direct_access_enabled,created_at
) VALUES(70002,70001,50101,1,'retained-model','upstream-retained',1,1,1000);

INSERT INTO logical_model(
    id,current_version_id,current_public_name,model_kind,description,revision,created_at,updated_at
) VALUES(71001,71002,'retained-logical','CHAT','retained logical',3,1000,2000);
INSERT INTO logical_model_version(
    id,logical_model_id,version_no,public_name,target_model_id,is_enabled,created_at
) VALUES(71002,71001,1,'retained-logical',70001,1,1000);

INSERT INTO request_patch_variant(
    id,model_id,current_version_id,current_suffix,revision,created_at,updated_at,
    provider_id,request_contract
) VALUES(72001,70001,72002,'retained',2,1000,2000,50101,'CHAT_COMPLETIONS');
INSERT INTO request_patch_variant_version(
    id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,
    rules_payload,payload_hash,created_at
) VALUES(72002,72001,1,'retained',1,1,1,'[]',zeroblob(32),1000);

INSERT INTO pricing_adjustment(
    id,model_id,name,description,factor_ppm,starts_at,ends_at,created_at
) VALUES(72501,70001,'retained adjustment',NULL,1100000,1000,3000,1000);

INSERT INTO api_key_version_acl_rule(
    api_key_version_id,rule_order,is_enabled,effect,target_kind,model_id,note
) VALUES(20101,1,1,'ALLOW','MODEL',70001,'retained ACL');
INSERT INTO api_key_quota_rollup(
    api_key_id,window_kind,window_start,request_count,known_token_lower_bound,token_usage_gap_count
) VALUES(10101,'DAY',0,7,1234,2);

INSERT INTO credit_account(
    id,api_key_id,currency_code,status,revision,created_at,updated_at
) VALUES(73001,10101,'USD','OPEN',2,1000,2000);
INSERT INTO credit_balance_projection(
    credit_account_id,revision,available_amount_picos,consumed_amount_picos,
    unknown_exposure_count,updated_at
) VALUES(73001,2,5000000,2000000,1,2000);
INSERT INTO credit_adjustment_receipt(
    operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,
    resulting_available_amount_picos,balance_revision,reason,created_at
) VALUES('00000000-0000-4000-8000-000000000731',73001,'ADD',5000000,5000000,
    5000000,2,'retained adjustment',2000);
INSERT INTO credit_transaction(
    id,credit_account_id,kind,amount_picos,manager_operation_id,created_at
) VALUES(73002,73001,'MANUAL_ADD',5000000,'00000000-0000-4000-8000-000000000731',2000);

INSERT INTO fx_rate_observation(
    id,kind,observed_at,server_local_date,idempotency_sha256,manual_reason
) VALUES(74001,'MANUAL',2000,'2026-09-20',zeroblob(32),'retained FX');
INSERT INTO fx_rate_fact(
    id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,
    rate_denominator,derivation,effective_at
) VALUES(74002,74001,0,'USD','CNY',7,1,'DIRECT',2000);

INSERT INTO rate_card(
    id,name_key,name,model_kind,currency_code,revision,created_at,updated_at
) VALUES(75001,'retired-v1-rate','Retired V1 Rate','CHAT','USD',0,1000,1000);
INSERT INTO rate_card_version(
    id,rate_card_id,version_no,effective_from,pricing_schema_version,pricing_payload,
    payload_hash,created_at
) VALUES(75002,75001,1,1000,1,'{}',zeroblob(32),1000);
COMMIT;
"#;
const POSTGRES_R103_RETAINED_GRAPH: &str = r#"
BEGIN;
INSERT INTO provider_credential(
    id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,
    secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,
    updated_at,credential_form
) VALUES(50002,50101,'retained credential','sk-test','1234',decode('0102','hex'),
    decode('0304','hex'),1,'retained-fingerprint','retained-hmac',TRUE,1000,1000,'API_KEY');

INSERT INTO model(
    id,provider_id,current_version_id,current_public_name,model_kind,billing_mode,
    current_rate_card_id,revision,created_at,updated_at
) VALUES(70001,50101,70002,'retained-model','CHAT','METERED',NULL,4,1000,2000);
INSERT INTO model_version(
    id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,
    direct_access_enabled,created_at
) VALUES(70002,70001,50101,1,'retained-model','upstream-retained',TRUE,TRUE,1000);

INSERT INTO logical_model(
    id,current_version_id,current_public_name,model_kind,description,revision,created_at,updated_at
) VALUES(71001,71002,'retained-logical','CHAT','retained logical',3,1000,2000);
INSERT INTO logical_model_version(
    id,logical_model_id,version_no,public_name,target_model_id,is_enabled,created_at
) VALUES(71002,71001,1,'retained-logical',70001,TRUE,1000);

INSERT INTO request_patch_variant(
    id,model_id,current_version_id,current_suffix,revision,created_at,updated_at,
    provider_id,request_contract
) VALUES(72001,70001,72002,'retained',2,1000,2000,50101,'CHAT_COMPLETIONS');
INSERT INTO request_patch_variant_version(
    id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,
    rules_payload,payload_hash,created_at
) VALUES(72002,72001,1,'retained',TRUE,TRUE,1,'[]',decode(repeat('00',32),'hex'),1000);

INSERT INTO pricing_adjustment(
    id,model_id,name,description,factor_ppm,starts_at,ends_at,created_at
) VALUES(72501,70001,'retained adjustment',NULL,1100000,1000,3000,1000);

INSERT INTO api_key_version_acl_rule(
    api_key_version_id,rule_order,is_enabled,effect,target_kind,model_id,note
) VALUES(20101,1,TRUE,'ALLOW','MODEL',70001,'retained ACL');
INSERT INTO api_key_quota_rollup(
    api_key_id,window_kind,window_start,request_count,known_token_lower_bound,token_usage_gap_count
) VALUES(10101,'DAY',0,7,1234,2);

INSERT INTO credit_account(
    id,api_key_id,currency_code,status,revision,created_at,updated_at
) VALUES(73001,10101,'USD','OPEN',2,1000,2000);
INSERT INTO credit_balance_projection(
    credit_account_id,revision,available_amount_picos,consumed_amount_picos,
    unknown_exposure_count,updated_at
) VALUES(73001,2,5000000,2000000,1,2000);
INSERT INTO credit_adjustment_receipt(
    operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,
    resulting_available_amount_picos,balance_revision,reason,created_at
) VALUES('00000000-0000-4000-8000-000000000731',73001,'ADD',5000000,5000000,
    5000000,2,'retained adjustment',2000);
INSERT INTO credit_transaction(
    id,credit_account_id,kind,amount_picos,manager_operation_id,created_at
) VALUES(73002,73001,'MANUAL_ADD',5000000,'00000000-0000-4000-8000-000000000731',2000);

INSERT INTO fx_rate_observation(
    id,kind,observed_at,server_local_date,idempotency_sha256,manual_reason
) VALUES(74001,'MANUAL',2000,'2026-09-20',decode(repeat('00',32),'hex'),'retained FX');
INSERT INTO fx_rate_fact(
    id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,
    rate_denominator,derivation,effective_at
) VALUES(74002,74001,0,'USD','CNY',7,1,'DIRECT',2000);

INSERT INTO rate_card(
    id,name_key,name,model_kind,currency_code,revision,created_at,updated_at
) VALUES(75001,'retired-v1-rate','Retired V1 Rate','CHAT','USD',0,1000,1000);
INSERT INTO rate_card_version(
    id,rate_card_id,version_no,effective_from,pricing_schema_version,pricing_payload,
    payload_hash,created_at
) VALUES(75002,75001,1,1000,1,'{}',decode(repeat('00',32),'hex'),1000);
COMMIT;
"#;

fn install_r103_sqlite_fixture(db_url: &str) {
    install_r103_sqlite_fixture_with_graph(db_url, SQLITE_R103_RETAINED_GRAPH);
}

fn install_r101_sqlite_fixture(db_url: &str) {
    let mut fixture = SqliteConnection::establish(db_url).expect("R10.1 fixture should connect");
    fixture
        .batch_execute("PRAGMA foreign_keys=ON;")
        .expect("R10.1 fixture foreign keys should enable");
    fixture
        .batch_execute(SQLITE_R103_BASELINE)
        .expect("R10.1 baseline should install");
    fixture
        .batch_execute(R101_MARKER)
        .expect("R10.1 registration should install");
    fixture
        .batch_execute(SQLITE_R103_AUTH_DATA)
        .expect("R10.1 retained authentication should install");
    fixture
        .batch_execute(SQLITE_R103_RETAINED_GRAPH)
        .expect("R10.1 retained graph should install");
}

fn install_r103_sqlite_fixture_with_graph(db_url: &str, retained_graph: &str) {
    let mut fixture = SqliteConnection::establish(db_url).expect("R10.3 fixture should connect");
    fixture
        .batch_execute("PRAGMA foreign_keys=ON;")
        .expect("R10.3 fixture foreign keys should enable");
    fixture
        .batch_execute(SQLITE_R103_BASELINE)
        .expect("R10.3 baseline should install");
    fixture
        .batch_execute(SQLITE_R103_POLICY)
        .expect("R10.3 policy should install");
    fixture
        .batch_execute(R103_MARKER)
        .expect("R10.3 registrations should install");
    fixture
        .batch_execute(SQLITE_R103_AUTH_DATA)
        .expect("R10.3 retained state should install");
    fixture
        .batch_execute(retained_graph)
        .expect("R10.3 configuration and governance graph should install");
}

#[test]
fn sqlite_startup_upgrades_r103_prefix_and_preserves_complete_authentication_state() {
    let temp_dir = tempfile::tempdir().expect("R10.3 upgrade temp dir should create");
    let path = temp_dir.path().join("r103.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    install_r103_sqlite_fixture(db_url);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("R10.3 registration prefix should upgrade"),
    );

    let mut upgraded = SqliteConnection::establish(db_url).expect("upgraded database should open");
    for (table, expected) in [
        ("api_key", 6),
        ("api_key_version", 6),
        ("api_key_credential", 6),
        ("manager_credential", 1),
        ("manager_auth_instance", 3),
        ("manager_totp_recovery_code", 1),
        ("provider", 1),
        ("provider_version", 1),
        ("provider_credential", 1),
        ("model", 1),
        ("model_version", 1),
        ("model_version_capability", 1),
        ("logical_model", 1),
        ("logical_model_version", 1),
        ("model_billing_profile", 1),
        ("model_billing_profile_version", 1),
        ("request_patch_variant", 1),
        ("request_patch_variant_version", 1),
        ("api_key_version_acl_rule", 1),
        ("api_key_quota_rollup", 1),
        ("credit_account", 1),
        ("credit_balance_projection", 1),
        ("credit_adjustment_receipt", 1),
        ("credit_transaction", 1),
        ("fx_rate_observation", 1),
        ("fx_rate_fact", 1),
        ("pricing_adjustment", 1),
    ] {
        let count = diesel::sql_query(format!("SELECT COUNT(*) AS value FROM {table}"))
            .get_result::<IntegerValue>(&mut upgraded)
            .expect("retained table should query")
            .value;
        assert_eq!(count, expected, "{table} must retain every R10.3 row");
    }
    assert_eq!(
        diesel::sql_query(
            "SELECT capability AS value FROM model_version_capability WHERE model_version_id=70002",
        )
        .get_result::<TextValue>(&mut upgraded)
        .unwrap()
        .value,
        "CONVERSATION"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT capability_policy AS value FROM logical_model_version WHERE id=71002",
        )
        .get_result::<TextValue>(&mut upgraded)
        .unwrap()
        .value,
        "FOLLOW_TARGET"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT billing_mode AS value FROM model_billing_profile_version WHERE model_id=70001",
        )
        .get_result::<TextValue>(&mut upgraded)
        .unwrap()
        .value,
        "METERED"
    );
    assert_eq!(
        diesel::sql_query("SELECT available_amount_picos AS value FROM credit_balance_projection WHERE credit_account_id=73001")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        5_000_000
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM rate_card")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        0,
        "R10.3 pricing V1 cannot be treated as R10.2 pricing V2"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM __diesel_schema_migrations WHERE version='20260919090000'",
        )
        .get_result::<IntegerValue>(&mut upgraded)
        .unwrap()
        .value,
        1
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        11
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='request_usage_fact'",
        )
        .get_result::<IntegerValue>(&mut upgraded)
        .unwrap()
        .value,
        1,
        "R10.2 request evidence tables should be rebuilt"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='usage_fact'",
        )
        .get_result::<IntegerValue>(&mut upgraded)
        .unwrap()
        .value,
        0,
        "retired R10.3 usage table must be removed"
    );
    drop(upgraded);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("upgraded R10.2 database should restart without another migration"),
    );
}

#[test]
fn sqlite_startup_applies_r103_and_r102_increments_from_r101() {
    let temp_dir = tempfile::tempdir().expect("R10.1 upgrade temp dir should create");
    let path = temp_dir.path().join("r101.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    install_r101_sqlite_fixture(db_url);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("R10.1 database should apply both pending increments"),
    );

    let mut upgraded = SqliteConnection::establish(db_url).expect("upgraded database should open");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        11
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM api_key")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        6,
        "both increments must retain every API key state"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM manager_auth_instance")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        3,
        "both increments must retain Manager sessions"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT capability AS value FROM model_version_capability WHERE model_version_id=70002"
        )
        .get_result::<TextValue>(&mut upgraded)
        .unwrap()
        .value,
        "CONVERSATION"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM provider WHERE id=50101")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        1
    );
}

#[test]
fn sqlite_r103_upgrade_rolls_back_schema_and_data_when_retained_state_is_invalid() {
    let temp_dir = tempfile::tempdir().expect("R10.3 rollback temp dir should create");
    let path = temp_dir.path().join("r103-invalid.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let invalid_graph = SQLITE_R103_RETAINED_GRAPH
        .replacen("BEGIN;", "PRAGMA ignore_check_constraints=ON;BEGIN;", 1)
        .replacen("'CHAT','METERED'", "'INVALID_KIND','METERED'", 1)
        .replacen("COMMIT;", "COMMIT;PRAGMA ignore_check_constraints=OFF;", 1);
    install_r103_sqlite_fixture_with_graph(db_url, &invalid_graph);

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("invalid retained state must fail the R10.3 upgrade");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));

    let mut fixture =
        SqliteConnection::establish(db_url).expect("rolled-back source should reopen");
    assert_eq!(
        diesel::sql_query("SELECT model_kind AS value FROM model WHERE id=70001")
            .get_result::<TextValue>(&mut fixture)
            .unwrap()
            .value,
        "INVALID_KIND",
        "failed migration must restore the exact source data"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut fixture)
            .unwrap()
            .value,
        2,
        "failed migration must retain both R10.3 registrations"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='usage_fact'",
        )
        .get_result::<IntegerValue>(&mut fixture)
        .unwrap()
        .value,
        1,
        "failed migration must retain the R10.3 schema"
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='request_usage_fact'",
        )
        .get_result::<IntegerValue>(&mut fixture)
        .unwrap()
        .value,
        0,
        "failed migration must not leave R10.2 tables"
    );
}

#[test]
fn sqlite_r106_r108_increment_preserves_current_rows_and_accepts_new_identities() {
    let temp_dir = tempfile::tempdir().expect("R10.6/R10.8 upgrade temp dir should create");
    let path = temp_dir.path().join("r106-r108.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
    for sql in [
        SQLITE_R103_BASELINE,
        SQLITE_R103_POLICY,
        SQLITE_R102_IMAGE,
        SQLITE_RATE_CARD_ROOT,
        PRE_R106_R108_MARKER,
        SQLITE_R106_R108_RETAINED_GRAPH,
    ] {
        fixture
            .batch_execute(sql)
            .expect("current-prefix fixture should install");
    }
    drop(fixture);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("current prefix should apply the channel increment"),
    );
    let mut upgraded = SqliteConnection::establish(db_url).expect("upgraded fixture should open");
    for (sql, expected) in [
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=81002",
            "OPENAI|{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"responses\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT api_key_hash AS value FROM api_key_credential WHERE id=82003",
            "retained-api-key-hash",
        ),
        (
            "SELECT rules_version||'|'||actual_upstream_url AS value FROM request_channel_api_snapshot WHERE request_record_id=83001",
            "3|https://retained.invalid/v1/responses",
        ),
    ] {
        assert_eq!(
            diesel::sql_query(sql)
                .get_result::<TextValue>(&mut upgraded)
                .unwrap()
                .value,
            expected
        );
    }
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        11
    );
    upgraded
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(84001,84002,'cli-provider','CLI Provider',0,3000,3000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(84002,84001,1,'CLI Provider',1,'QUEUE',3000,'CLIPROXYAPI',2,'{\"base_url\":\"https://gateway.invalid/cli\",\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             COMMIT;",
        )
        .expect("new channel identity should satisfy the terminal schema");
    upgraded
        .batch_execute(
            "INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
             VALUES(83002,'00000000-0000-4000-8000-000000008302',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',2000,2010,10,17,zeroblob(32),X'0202020202020202020202020202020202020202020202020202020202020202');
             INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
             VALUES(83002,81001,81002,'OPENAI','responses','RESPONSES',4,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',0,37);",
        )
        .expect("new Rules V4 evidence should coexist with retained V3 evidence");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM request_channel_api_snapshot WHERE rules_version IN (3,4)")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        2
    );
    drop(upgraded);
    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("terminal schema should restart without replay"),
    );
}

#[test]
fn sqlite_r106_r108_increment_rolls_back_registration_schema_and_data_on_failure() {
    let temp_dir = tempfile::tempdir().expect("rollback temp dir should create");
    let path = temp_dir.path().join("r106-r108-invalid.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
    for sql in [
        SQLITE_R103_BASELINE,
        SQLITE_R103_POLICY,
        SQLITE_R102_IMAGE,
        SQLITE_RATE_CARD_ROOT,
        PRE_R106_R108_MARKER,
    ] {
        fixture
            .batch_execute(sql)
            .expect("current-prefix fixture should install");
    }
    fixture
        .batch_execute(
            "PRAGMA ignore_check_constraints=ON;
             BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(85001,85002,'invalid-provider','Invalid Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(85002,85001,1,'Invalid Provider',1,'QUEUE',1,'UNKNOWN_CHANNEL',2,'{}');
             COMMIT;
             PRAGMA ignore_check_constraints=OFF;",
        )
        .expect("invalid retained row should be injected only into the guarded fixture");
    drop(fixture);

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("invalid retained row must fail the increment");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    let mut rolled_back =
        SqliteConnection::establish(db_url).expect("rolled-back source should reopen");
    assert_eq!(
        diesel::sql_query("SELECT channel_type AS value FROM provider_version WHERE id=85002")
            .get_result::<TextValue>(&mut rolled_back)
            .unwrap()
            .value,
        "UNKNOWN_CHANNEL"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut rolled_back)
            .unwrap()
            .value,
        4
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'r10608_keep_%'"
        )
        .get_result::<IntegerValue>(&mut rolled_back)
        .unwrap()
        .value,
        0
    );
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r106_r108_current_prefix_preserves_rows_and_rolls_back_failures() {
    let db_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL database");
    let mut fixture = install_postgres_pre_r106_r108(&db_url);
    fixture
        .batch_execute(POSTGRES_R106_R108_RETAINED_GRAPH)
        .expect("PostgreSQL retained graph should install");
    drop(fixture);

    drop(
        StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
            .expect("PostgreSQL current prefix should apply the channel increment"),
    );
    let mut upgraded = PgConnection::establish(&db_url).expect("upgraded PostgreSQL should open");
    for (sql, expected) in [
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=81002",
            "OPENAI|{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"responses\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT api_key_hash AS value FROM api_key_credential WHERE id=82003",
            "retained-api-key-hash",
        ),
        (
            "SELECT rules_version::text||'|'||actual_upstream_url AS value FROM request_channel_api_snapshot WHERE request_record_id=83001",
            "3|https://retained.invalid/v1/responses",
        ),
    ] {
        assert_eq!(
            diesel::sql_query(sql)
                .get_result::<TextValue>(&mut upgraded)
                .unwrap()
                .value,
            expected
        );
    }
    upgraded
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(84001,84002,'sf-provider','SiliconFlow Provider',0,3000,3000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(84002,84001,1,'SiliconFlow Provider',TRUE,'QUEUE',3000,'SILICONFLOW',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
             VALUES(83002,'00000000-0000-4000-8000-000000008302',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',2000,2010,10,17,decode(repeat('00',32),'hex'),decode(repeat('02',32),'hex'));
             INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
             VALUES(83002,81001,81002,'OPENAI','responses','RESPONSES',4,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',FALSE,37);
             COMMIT;",
        )
        .expect("new channel and Rules V4 evidence should coexist with retained data");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        11
    );
    drop(upgraded);
    drop(
        StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
            .expect("terminal PostgreSQL schema should restart without replay"),
    );

    let mut invalid = install_postgres_pre_r106_r108(&db_url);
    invalid
        .batch_execute(
            "ALTER TABLE provider_version DROP CONSTRAINT provider_version_channel_type_check;
             ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check
               CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS')) NOT VALID;
             BEGIN;
             SET CONSTRAINTS ALL DEFERRED;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(85001,85002,'invalid-provider','Invalid Provider',0,1,1);
             ALTER TABLE provider_version DROP CONSTRAINT provider_version_channel_type_check;
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(85002,85001,1,'Invalid Provider',TRUE,'QUEUE',1,'UNKNOWN_CHANNEL',2,'{}');
             ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check
               CHECK (channel_type IN ('OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS')) NOT VALID;
             COMMIT;",
        )
        .expect("guarded invalid PostgreSQL source fixture should install");
    drop(invalid);
    let error = StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
        .err()
        .expect("invalid retained PostgreSQL row must fail the increment");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "postgres",
            ..
        }
    ));
    let mut rolled_back = PgConnection::establish(&db_url).expect("rolled-back source should open");
    assert_eq!(
        diesel::sql_query("SELECT channel_type AS value FROM provider_version WHERE id=85002")
            .get_result::<TextValue>(&mut rolled_back)
            .unwrap()
            .value,
        "UNKNOWN_CHANNEL"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut rolled_back)
            .unwrap()
            .value,
        4
    );
    rolled_back
        .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
        .expect("PostgreSQL fixture schema should clean up");
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_startup_upgrades_r101_and_r103_prefixes_and_preserves_retained_state() {
    let db_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL database");
    for (source, policy, marker) in [
        ("R10.1", None, R101_MARKER),
        ("R10.3", Some(POSTGRES_R103_POLICY), R103_MARKER),
    ] {
        let mut fixture =
            PgConnection::establish(&db_url).expect("PostgreSQL fixture should connect");
        fixture
            .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
            .expect("PostgreSQL fixture schema should reset");
        fixture
            .batch_execute(POSTGRES_R103_BASELINE)
            .expect("PostgreSQL R10.1 baseline should install");
        if let Some(policy) = policy {
            fixture
                .batch_execute(policy)
                .expect("PostgreSQL R10.3 increment should install");
        }
        fixture
            .batch_execute(marker)
            .expect("PostgreSQL source registrations should install");
        fixture
            .batch_execute(POSTGRES_R103_AUTH_DATA)
            .expect("PostgreSQL authentication state should install");
        fixture
            .batch_execute(POSTGRES_R103_RETAINED_GRAPH)
            .expect("PostgreSQL retained graph should install");
        drop(fixture);

        drop(
            StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5)).unwrap_or_else(
                |error| panic!("PostgreSQL {source} database should upgrade: {error}"),
            ),
        );

        let mut upgraded =
            PgConnection::establish(&db_url).expect("upgraded PostgreSQL should open");
        for (table, expected) in [
            ("api_key", 6),
            ("manager_auth_instance", 3),
            ("provider_credential", 1),
            ("model", 1),
            ("model_version_capability", 1),
            ("logical_model", 1),
            ("model_billing_profile", 1),
            ("request_patch_variant", 1),
            ("api_key_version_acl_rule", 1),
            ("api_key_quota_rollup", 1),
            ("credit_account", 1),
            ("credit_transaction", 1),
            ("fx_rate_fact", 1),
            ("pricing_adjustment", 1),
        ] {
            let count = diesel::sql_query(format!("SELECT COUNT(*) AS value FROM {table}"))
                .get_result::<IntegerValue>(&mut upgraded)
                .expect("retained PostgreSQL table should query")
                .value;
            assert_eq!(
                count, expected,
                "{source}/{table} must retain every selected row"
            );
        }
        assert_eq!(
            diesel::sql_query(
                "SELECT capability AS value FROM model_version_capability WHERE model_version_id=70002",
            )
            .get_result::<TextValue>(&mut upgraded)
            .unwrap()
            .value,
            "CONVERSATION"
        );
        assert_eq!(
            diesel::sql_query("SELECT COUNT(*) AS value FROM rate_card")
                .get_result::<IntegerValue>(&mut upgraded)
                .unwrap()
                .value,
            0
        );
        assert_eq!(
            diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
                .get_result::<IntegerValue>(&mut upgraded)
                .unwrap()
                .value,
            11
        );
        drop(upgraded);
        drop(
            StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
                .expect("upgraded PostgreSQL R10.2 database should restart"),
        );
    }

    let mut cleanup = PgConnection::establish(&db_url).expect("PostgreSQL cleanup should connect");
    cleanup
        .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
        .expect("PostgreSQL fixture schema should clean up");
}

#[test]
fn sqlite_startup_connection_applies_migrations_and_fixed_pragmas() {
    let temp_dir = tempfile::tempdir().expect("sqlite startup temp dir should create");
    let db_url = temp_dir.path().join("startup.sqlite");
    let mut startup = StartupDatabaseConnection::establish(
        db_url.to_str().expect("sqlite path should be UTF-8"),
        Duration::from_secs(5),
    )
    .expect("sqlite startup connection should establish");
    let connection = startup
        .sqlite_connection()
        .expect("startup backend should be sqlite");

    let busy_timeout = diesel::sql_query("SELECT timeout AS value FROM pragma_busy_timeout")
        .get_result::<IntegerValue>(connection)
        .expect("busy timeout should query")
        .value;
    let migration_count =
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(connection)
            .expect("migration count should query")
            .value;
    let journal_mode = diesel::sql_query("SELECT journal_mode AS value FROM pragma_journal_mode")
        .get_result::<TextValue>(connection)
        .expect("journal mode should query")
        .value;
    let foreign_keys = diesel::sql_query("SELECT foreign_keys AS value FROM pragma_foreign_keys")
        .get_result::<IntegerValue>(connection)
        .expect("foreign key mode should query")
        .value;
    let foreign_key_violations =
        diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
            .get_result::<IntegerValue>(connection)
            .expect("foreign key check should query")
            .value;
    let synchronous = diesel::sql_query("SELECT synchronous AS value FROM pragma_synchronous")
        .get_result::<IntegerValue>(connection)
        .expect("synchronous mode should query")
        .value;

    assert_eq!(busy_timeout, 5_000);
    assert_eq!(journal_mode, "wal");
    assert_eq!(foreign_keys, 1);
    assert_eq!(foreign_key_violations, 0);
    assert_eq!(synchronous, 2, "startup must retain SQLite FULL default");
    assert!(migration_count > 0);
}

#[test]
fn sqlite_startup_runs_the_registered_chain_without_catalog_fingerprinting() {
    let temp_dir = tempfile::tempdir().expect("unregistered schema temp dir should create");
    let path = temp_dir.path().join("unregistered.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture
        .batch_execute(
            "CREATE TABLE unrelated_data (id INTEGER PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO unrelated_data VALUES (1, 'preserve-me');
             CREATE VIEW unrelated_view AS SELECT id FROM unrelated_data;",
        )
        .expect("unrelated fixture should apply");
    drop(fixture);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("normal migrations should initialize an unregistered database"),
    );

    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should reconnect");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut fixture)
            .unwrap()
            .value,
        11
    );
    assert_eq!(
        diesel::sql_query("SELECT value FROM unrelated_data WHERE id=1")
            .get_result::<TextValue>(&mut fixture)
            .unwrap()
            .value,
        "preserve-me"
    );
}

#[test]
fn sqlite_startup_does_not_ignore_a_view_named_like_migration_bookkeeping() {
    let temp_dir = tempfile::tempdir().expect("marker view temp dir should create");
    let path = temp_dir.path().join("marker-view.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture
        .batch_execute("CREATE VIEW __diesel_schema_migrations AS SELECT 'unknown' AS version;")
        .expect("marker view fixture should install");
    drop(fixture);
    let original_bytes = std::fs::read(&path).unwrap();

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("a bookkeeping-named view is still an unsupported user relation");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
}

/// R10.4/R10.7 increment: the fifth current prefix must upgrade to fourteen
/// channel identities and Rules V5 while every retained row keeps its bytes.
#[test]
fn sqlite_r104_r107_increment_preserves_rules_v3_v4_and_accepts_v5_identities() {
    let temp_dir = tempfile::tempdir().expect("R10.4/R10.7 upgrade temp dir should create");
    let path = temp_dir.path().join("r104-r107.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
    for sql in [
        SQLITE_R103_BASELINE,
        SQLITE_R103_POLICY,
        SQLITE_R102_IMAGE,
        SQLITE_RATE_CARD_ROOT,
        SQLITE_R106_R108_CHANNELS,
        PRE_R104_R107_MARKER,
        SQLITE_R106_R108_RETAINED_GRAPH,
    ] {
        fixture
            .batch_execute(sql)
            .expect("five-migration prefix fixture should install");
    }
    // A V4 snapshot and a twelve-channel Provider version must already exist
    // before the increment, so the upgrade has to preserve them in place.
    fixture
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(86001,86002,'v4-provider','V4 Provider',0,4000,4000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(86002,86001,1,'V4 Provider',1,'QUEUE',4000,'SILICONFLOW',2,'{\"base_url_override\":\"https://retained.invalid/v1\",\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
             VALUES(83003,'00000000-0000-4000-8000-000000008303',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',3000,3010,10,17,zeroblob(32),X'0303030303030303030303030303030303030303030303030303030303030303');
             INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
             VALUES(83003,81001,81002,'OPENAI','responses','RESPONSES',4,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',0,37);
             COMMIT;",
        )
        .expect("retained V4 graph should install before the increment");
    drop(fixture);

    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("five-migration prefix should apply the R10.4/R10.7 increment"),
    );
    let mut upgraded = SqliteConnection::establish(db_url).expect("upgraded fixture should open");
    for (sql, expected) in [
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=81002",
            "OPENAI|{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"responses\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=86002",
            "SILICONFLOW|{\"base_url_override\":\"https://retained.invalid/v1\",\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT api_key_hash AS value FROM api_key_credential WHERE id=82003",
            "retained-api-key-hash",
        ),
        (
            "SELECT secret_key_fingerprint AS value FROM provider_credential WHERE id=81003",
            "retained-fingerprint",
        ),
        (
            "SELECT rules_version||'|'||actual_upstream_url AS value FROM request_channel_api_snapshot WHERE request_record_id=83001",
            "3|https://retained.invalid/v1/responses",
        ),
        (
            "SELECT rules_version||'|'||actual_upstream_url AS value FROM request_channel_api_snapshot WHERE request_record_id=83003",
            "4|https://retained.invalid/v1/responses",
        ),
    ] {
        assert_eq!(
            diesel::sql_query(sql)
                .get_result::<TextValue>(&mut upgraded)
                .unwrap()
                .value,
            expected
        );
    }
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        11
    );
    // Both new channel identities and a Rules V5 snapshot must be admitted.
    upgraded
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(87001,87002,'or-provider','OpenRouter Provider',0,5000,5000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(87002,87001,1,'OpenRouter Provider',1,'QUEUE',5000,'OPENROUTER',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]},\"options\":{\"enforce_parameter_support\":true}}');
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(87003,87001,2,'OpenCode Zen Provider',1,'QUEUE',5000,'OPENCODE_ZEN',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
             VALUES(87004,87001,'openrouter provider key','sk-openrouter','7004',X'0a0b',X'0c0d',1,'openrouter-fingerprint','openrouter-hmac',1,5000,5000,'API_KEY');
             COMMIT;",
        )
        .expect("both new channel identities should satisfy the terminal schema");
    upgraded
        .batch_execute(
            "INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
             VALUES(83004,'00000000-0000-4000-8000-000000008304',82001,82002,82003,'CONVERSATION','OPENAI','retained-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','headers_committed',4000,4010,10,17,zeroblob(32),X'0404040404040404040404040404040404040404040404040404040404040404');
             INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
             VALUES(83004,87001,87002,'OPENROUTER','chat_completions','CHAT_COMPLETIONS',5,'CHANNEL_DEFAULT',87004,'API_KEY','sk-openrouter','7004','POST','https://openrouter.ai/api/v1/chat/completions',0,43);",
        )
        .expect("Rules V5 evidence should coexist with retained V3 and V4 evidence");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM request_channel_api_snapshot WHERE rules_version IN (3,4,5)")
            .get_result::<IntegerValue>(&mut upgraded)
            .unwrap()
            .value,
        3
    );
    // Rules V6 is not part of this increment and must still be refused.
    assert!(
        upgraded
            .batch_execute(
                "INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
                 VALUES(83001,81001,81002,'OPENAI','responses','RESPONSES',6,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',0,37);"
            )
            .is_err(),
        "an unregistered future rules version must not be admitted"
    );
    drop(upgraded);
    drop(
        StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
            .expect("terminal schema should restart without replay"),
    );
}

#[test]
fn sqlite_r104_r107_increment_rolls_back_registration_schema_and_data_on_failure() {
    let temp_dir = tempfile::tempdir().expect("rollback temp dir should create");
    let path = temp_dir.path().join("r104-r107-invalid.sqlite");
    let db_url = path.to_str().expect("sqlite path should be UTF-8");
    let mut fixture = SqliteConnection::establish(db_url).expect("fixture should connect");
    fixture.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
    for sql in [
        SQLITE_R103_BASELINE,
        SQLITE_R103_POLICY,
        SQLITE_R102_IMAGE,
        SQLITE_RATE_CARD_ROOT,
        SQLITE_R106_R108_CHANNELS,
        PRE_R104_R107_MARKER,
    ] {
        fixture
            .batch_execute(sql)
            .expect("five-migration prefix fixture should install");
    }
    fixture
        .batch_execute(
            "PRAGMA ignore_check_constraints=ON;
             BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(88001,88002,'invalid-provider','Invalid Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(88002,88001,1,'Invalid Provider',1,'QUEUE',1,'UNKNOWN_CHANNEL',2,'{}');
             COMMIT;
             PRAGMA ignore_check_constraints=OFF;",
        )
        .expect("invalid retained row should be injected only into the guarded fixture");
    drop(fixture);

    let error = StartupDatabaseConnection::establish(db_url, Duration::from_secs(5))
        .err()
        .expect("invalid retained row must fail the increment");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "sqlite",
            ..
        }
    ));
    let mut rolled_back =
        SqliteConnection::establish(db_url).expect("rolled-back source should reopen");
    assert_eq!(
        diesel::sql_query("SELECT channel_type AS value FROM provider_version WHERE id=88002")
            .get_result::<TextValue>(&mut rolled_back)
            .unwrap()
            .value,
        "UNKNOWN_CHANNEL"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut rolled_back)
            .unwrap()
            .value,
        5
    );
    assert_eq!(
        diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'r10407_keep_%'"
        )
        .get_result::<IntegerValue>(&mut rolled_back)
        .unwrap()
        .value,
        0
    );
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r104_r107_current_prefix_preserves_rows_and_rolls_back_failures() {
    let db_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL database");
    let mut fixture = PgConnection::establish(&db_url).expect("PostgreSQL fixture should connect");
    fixture
        .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
        .expect("PostgreSQL fixture schema should reset");
    for sql in [
        POSTGRES_R103_BASELINE,
        POSTGRES_R103_POLICY,
        POSTGRES_R102_IMAGE,
        POSTGRES_RATE_CARD_ROOT,
        POSTGRES_R106_R108_CHANNELS,
        PRE_R104_R107_MARKER,
        POSTGRES_R106_R108_RETAINED_GRAPH,
    ] {
        fixture
            .batch_execute(sql)
            .expect("PostgreSQL five-migration prefix fixture should install");
    }
    fixture
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(86001,86002,'v4-provider','V4 Provider',0,4000,4000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(86002,86001,1,'V4 Provider',TRUE,'QUEUE',4000,'SILICONFLOW',2,'{\"base_url_override\":\"https://retained.invalid/v1\",\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             COMMIT;",
        )
        .expect("retained V4 Provider version should install before the increment");
    drop(fixture);

    drop(
        StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
            .expect("PostgreSQL five-migration prefix should apply R10.4/R10.7"),
    );
    let mut upgraded = PgConnection::establish(&db_url).expect("upgraded PostgreSQL should open");
    for (sql, expected) in [
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=81002",
            "OPENAI|{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"responses\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT channel_type||'|'||config_json AS value FROM provider_version WHERE id=86002",
            "SILICONFLOW|{\"base_url_override\":\"https://retained.invalid/v1\",\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}",
        ),
        (
            "SELECT api_key_hash AS value FROM api_key_credential WHERE id=82003",
            "retained-api-key-hash",
        ),
        (
            "SELECT rules_version::text||'|'||actual_upstream_url AS value FROM request_channel_api_snapshot WHERE request_record_id=83001",
            "3|https://retained.invalid/v1/responses",
        ),
    ] {
        assert_eq!(
            diesel::sql_query(sql)
                .get_result::<TextValue>(&mut upgraded)
                .unwrap()
                .value,
            expected
        );
    }
    upgraded
        .batch_execute(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(87001,87002,'zen-provider','Zen Provider',0,5000,5000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(87002,87001,1,'Zen Provider',TRUE,'QUEUE',5000,'OPENCODE_ZEN',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(87003,87001,2,'OpenRouter Provider',TRUE,'QUEUE',5000,'OPENROUTER',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]},\"options\":{\"enforce_parameter_support\":false}}');
             COMMIT;",
        )
        .expect("both new channel identities should satisfy the PostgreSQL terminal schema");
    // Rules V6 is still refused after the increment replaced the constraint.
    let refused = upgraded.batch_execute(
        "INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
         VALUES(83001,81001,81002,'OPENAI','responses','RESPONSES',6,'CHANNEL_DEFAULT',81003,'API_KEY','sk-retained','1003','POST','https://retained.invalid/v1/responses',FALSE,37);",
    );
    assert!(refused.is_err(), "Rules V6 must stay outside the chain");
    drop(upgraded);

    // A failing increment must roll the registration, schema and rows back.
    // The fixture is reset to the five-migration prefix again, because the
    // successful upgrade above already consumed the pending increment.
    let mut failure_fixture =
        PgConnection::establish(&db_url).expect("PostgreSQL fixture should reconnect");
    failure_fixture
        .batch_execute("DROP SCHEMA public CASCADE;CREATE SCHEMA public;")
        .expect("PostgreSQL fixture schema should reset");
    for sql in [
        POSTGRES_R103_BASELINE,
        POSTGRES_R103_POLICY,
        POSTGRES_R102_IMAGE,
        POSTGRES_RATE_CARD_ROOT,
        POSTGRES_R106_R108_CHANNELS,
        PRE_R104_R107_MARKER,
        POSTGRES_R106_R108_RETAINED_GRAPH,
    ] {
        failure_fixture
            .batch_execute(sql)
            .expect("PostgreSQL five-migration prefix fixture should reinstall");
    }
    failure_fixture
        .batch_execute(
            "BEGIN;
             ALTER TABLE provider_version DROP CONSTRAINT provider_version_channel_type_check;
             ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check CHECK (channel_type <> '');
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
             VALUES(89001,89002,'invalid-provider','Invalid Provider',0,6000,6000);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
             VALUES(89002,89001,1,'Invalid Provider',TRUE,'QUEUE',6000,'UNKNOWN_CHANNEL',2,'{}');
             COMMIT;",
        )
        .expect("failure injection should install");
    drop(failure_fixture);
    let error = StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5))
        .err()
        .expect("a rejected channel identity must fail the increment");
    assert!(matches!(
        error,
        DatabaseInitError::Migration {
            backend: "postgres",
            ..
        }
    ));
    let mut rolled_back =
        PgConnection::establish(&db_url).expect("rolled-back PostgreSQL should reopen");
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*)::bigint AS value FROM __diesel_schema_migrations")
            .get_result::<IntegerValue>(&mut rolled_back)
            .unwrap()
            .value,
        5
    );
    assert_eq!(
        diesel::sql_query("SELECT channel_type AS value FROM provider_version WHERE id=89002")
            .get_result::<TextValue>(&mut rolled_back)
            .unwrap()
            .value,
        "UNKNOWN_CHANNEL",
        "a failed increment must leave the retained row untouched"
    );
    assert_eq!(
        diesel::sql_query("SELECT channel_type AS value FROM provider_version WHERE id=81002")
            .get_result::<TextValue>(&mut rolled_back)
            .unwrap()
            .value,
        "OPENAI",
        "a failed increment must leave every retained row in place"
    );
}
