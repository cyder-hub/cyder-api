use super::support::Database;
use serde_json::Value;

macro_rules! both_databases {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[test]
        fn $sqlite() {
            $body(&mut Database::sqlite_base_ddl());
        }
        #[test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        fn $postgres() {
            $body(&mut Database::postgres_base_ddl());
        }
    };
}

const TABLE_WIDTHS: &[(&str, usize)] = &[
    ("system_setting", 4),
    ("users", 11),
    ("user_auth_session", 12),
    ("user_totp", 6),
    ("user_totp_recovery_code", 3),
    ("api_key", 10),
    ("api_key_credential", 9),
    ("user_admission_policy", 6),
    ("user_group", 9),
    ("user_group_member", 2),
    ("user_sensitive_content_policy", 7),
    ("provider", 8),
    ("provider_version", 7),
    ("provider_credential", 14),
    ("model", 8),
    ("model_version", 9),
    ("model_version_capability", 2),
    ("logical_model", 8),
    ("logical_model_version", 7),
    ("logical_model_version_capability", 2),
    ("user_group_model_rule", 7),
    ("pricing_schedule", 7),
    ("pricing_schedule_version", 7),
    ("rate_card", 10),
    ("rate_card_version", 8),
    ("model_billing_profile", 7),
    ("model_billing_profile_version", 6),
    ("pricing_adjustment", 9),
    ("fx_rate_fact", 8),
    ("request_patch_variant", 10),
    ("request_patch_variant_version", 7),
    ("credit_account", 6),
    ("credit_adjustment_receipt", 8),
    ("credit_replenishment_plan", 8),
    ("credit_replenishment_plan_version", 8),
    ("credit_replenishment_cycle", 7),
    ("request_record", 30),
    ("request_record_data", 29),
    ("request_record_tool", 28),
    ("request_artifact", 14),
    ("request_sensitive_content_summary", 2),
    ("credit_transaction", 8),
    ("operation_audit", 8),
];

#[test]
fn sqlite_catalog() {
    catalog(false);
}

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_catalog() {
    catalog(true);
}

fn catalog(postgres: bool) {
    use cyder_database::test_support::BootstrapFailure;

    let mut fixture = super::bootstrap::Fixture::new(postgres);
    assert!(fixture.initialize(BootstrapFailure::None).unwrap());
    let db = &mut fixture.db;
    let (query, expected) = if db.is_postgres() {
        (
            include_str!("schema/postgres-catalog.sql"),
            include_str!("schema/postgres-catalog.json"),
        )
    } else {
        (
            include_str!("schema/sqlite-catalog.sql"),
            include_str!("schema/sqlite-catalog.json"),
        )
    };
    // Compare the migrated business schema with the independently reviewed physical catalog.
    let mut actual: Value = serde_json::from_str(&db.text(query)).unwrap();
    if postgres {
        for kind in ["columns", "constraints", "indexes"] {
            actual[kind]
                .as_array_mut()
                .unwrap()
                .retain(|row| row["table"] != "__diesel_schema_migrations");
        }
    } else {
        actual
            .as_array_mut()
            .unwrap()
            .retain(|row| row["table"] != "__diesel_schema_migrations");
    }
    let expected: Value = serde_json::from_str(expected).unwrap();
    assert_eq!(
        actual, expected,
        "complete migrated catalog differs (including checks, defaults, keys, indexes, triggers and function bodies)"
    );
    assert_eq!(TABLE_WIDTHS.len(), 43);
    assert_eq!(
        TABLE_WIDTHS.iter().map(|(_, width)| width).sum::<usize>(),
        386
    );
    for (table, width) in TABLE_WIDTHS {
        let count = if db.is_postgres() {
            format!(
                "SELECT count(*)::text AS value FROM information_schema.columns WHERE table_schema='public' AND table_name='{table}'"
            )
        } else {
            format!("SELECT CAST(count(*) AS TEXT) AS value FROM pragma_table_info('{table}')")
        };
        assert_eq!(db.text(&count), width.to_string(), "{table}");
        assert_eq!(
            db.text(&format!(
                "SELECT CAST(count(*) AS TEXT) AS value FROM {table}"
            )),
            match *table {
                "system_setting" => "3",
                "fx_rate_fact" => "1",
                _ => "0",
            },
            "unexpected startup rows in {table}"
        );
    }
    if db.is_postgres() {
        let constraints = actual["constraints"].as_array().unwrap();
        assert_eq!(constraints.iter().filter(|c| c["type"] == "f").count(), 66);
        assert_eq!(
            constraints.iter().filter(|c| c["deferred"] == true).count(),
            10
        );
        assert_eq!(constraints.iter().filter(|c| c["type"] == "u").count(), 16);
        assert_eq!(constraints.iter().filter(|c| c["type"] == "p").count(), 43);
        assert_eq!(actual["indexes"].as_array().unwrap().len() - 16 - 43, 53);
        assert_eq!(actual["triggers"].as_array().unwrap().len(), 43);
        assert_eq!(actual["functions"].as_array().unwrap().len(), 33);
        assert_eq!(db.text("SELECT count(*)::text AS value FROM pg_proc WHERE pronamespace='public'::regnamespace AND proname IN ('json_text_valid','json_text_type','system_setting_value_valid','date_text_valid') AND proisstrict AND provolatile='i'"), "4");
    } else {
        assert_eq!(
            db.text("SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_schema WHERE type='table' AND name<>'__diesel_schema_migrations'"),
            "43"
        );
        assert_eq!(db.text("SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_schema WHERE type='index' AND sql IS NOT NULL"), "53");
        assert_eq!(
            db.text(
                "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_schema WHERE type='trigger'"
            ),
            "65"
        );
        assert_eq!(db.text("SELECT CAST(count(*) AS TEXT) AS value FROM (SELECT s.name,f.id FROM sqlite_schema s, pragma_foreign_key_list(s.name) f WHERE s.type='table' GROUP BY s.name,f.id)"), "66");
        let definitions = actual
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["kind"] == "table")
            .map(|o| o["sql"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            definitions.matches("DEFERRABLE INITIALLY DEFERRED").count(),
            10
        );
        assert_eq!(
            db.text("SELECT CAST(foreign_keys AS TEXT) AS value FROM pragma_foreign_keys"),
            "1"
        );
        assert_eq!(
            db.text("SELECT integrity_check AS value FROM pragma_integrity_check"),
            "ok"
        );
    }
    db.execute("BEGIN");
    db.check_foreign_keys();
    db.execute("ROLLBACK");
}

#[tokio::test]
async fn sqlite_provider_channel_text_requires_known_application_value() {
    provider_channel_text(false).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_provider_channel_text_requires_known_application_value() {
    provider_channel_text(true).await;
}

async fn provider_channel_text(postgres: bool) {
    use cyder_database::{
        error::PersistenceError,
        provider::{ProviderVersionedRepository, ProviderVersionedRepositoryError},
    };
    let mut fixture = super::bootstrap::Fixture::new(postgres);
    let runtime = fixture.runtime().await;
    fixture.db.execute(
        "BEGIN;
         INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
         VALUES(100,101,'fixture','Provider',0,1,1);
         INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
         VALUES(101,100,true,'QUEUE',1,'UNKNOWN_CHANNEL_FIXTURE','{}');
         COMMIT",
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT channel_type AS value FROM provider_version WHERE id=101"),
        "UNKNOWN_CHANNEL_FIXTURE"
    );
    let null_error = fixture
        .db
        .try_execute(
            "INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
             VALUES(102,100,true,'QUEUE',1,NULL,'{}')",
        )
        .unwrap_err();
    assert!(matches!(
        null_error,
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::NotNullViolation,
            _
        )
    ));
    assert!(null_error.to_string().contains("channel_type"));
    let error = ProviderVersionedRepository::get(&runtime, 100)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            ProviderVersionedRepositoryError::Persistence(PersistenceError::DatabaseFatal(Some(ref message)))
                if message.contains("Unrecognized enum variant: 'UNKNOWN_CHANNEL_FIXTURE'")
        ),
        "{error:?}"
    );
    assert!(runtime.close_and_drain().await.completed);
}

fn user(db: &mut Database, id: i64, enabled: bool, role: &str) {
    db.execute(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch) VALUES({id},'user{id}','User',{enabled},0,1,1,'{role}','$argon2id$synthetic-verifier','11111111-1111-1111-1111-111111111111')"));
}

fn key(db: &mut Database) {
    user(db, 1, true, "user");
    db.execute("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(10,1,'Key',true,0,1,1);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(11,10,'synthetic-hash','mask',1)");
}

fn model(db: &mut Database) {
    db.execute("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(100,101,'provider','Provider',0,1,1);
        INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) VALUES(101,100,true,'QUEUE',1,'OPENAI_COMPATIBLE','{}');
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(200,100,201,'model',0,1,1);
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(201,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(201,200,100,'model','upstream',true,true,1)");
}

fn prices(db: &mut Database) {
    model(db);
    db.execute("INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,revision,created_at,updated_at) VALUES(300,'card','Card','CONVERSATION','USD',0,1,1);
        INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,created_at) VALUES(301,300,100,'{\"standard\":{},\"scheduled\":null}',1);
        INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,created_at) VALUES(400,200,'Free',0,1,100,1)");
}

fn record(db: &mut Database, primary_references: bool) {
    key(db);
    db.execute("INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source)
        VALUES(1000,'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',1,10,11,'CONVERSATION','OPENAI','ERROR','not_visible','NOT_DISPATCHED','NOT_FORMED',10,0,20,'STANDARD')");
    let references = if primary_references {
        "301,400"
    } else {
        "NULL,NULL"
    };
    db.execute(&format!("INSERT INTO request_record_data(request_record_id,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,request_transform_status,response_transform_status,detail_json,billing_json,rate_card_version_id,pricing_adjustment_id)
        VALUES(1000,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','NOT_EXECUTED','NOT_EXECUTED','{{}}','{{}}',{references})"));
}

both_databases!(sqlite_settings, postgres_settings, settings);
fn settings(db: &mut Database) {
    for (key, valid, invalid) in [
        (
            "user.max_keys_per_user",
            vec!["1", "2147483647"],
            vec!["0", "2147483648", "null", "true", "\"5\"", "1.5"],
        ),
        (
            "user.default_group_id",
            vec!["null", "1", "9223372036854775807"],
            vec!["0", "-1", "true", "1.5", "9223372036854775808"],
        ),
        (
            "fx.automatic_enabled",
            vec!["true", "false"],
            vec!["0", "1", "null", "{}"],
        ),
        (
            "diagnostic.consumer_key_id",
            vec!["null", "1"],
            vec!["0", "false", "[]"],
        ),
    ] {
        db.execute(&format!(
            "INSERT INTO system_setting VALUES('{key}','{}',0,1)",
            valid[0]
        ));
        for value in valid {
            db.execute(&format!("UPDATE system_setting SET value_json='{value}',revision=revision WHERE setting_key='{key}'"));
        }
        for value in invalid {
            db.rejects(&format!(
                "UPDATE system_setting SET value_json='{value}' WHERE setting_key='{key}'"
            ));
        }
    }
    db.rejects("INSERT INTO system_setting VALUES('unknown','null',0,1)");
    db.rejects("UPDATE system_setting SET value_json=NULL");
    db.rejects("UPDATE system_setting SET value_json='{'");
    db.rejects("UPDATE system_setting SET revision=-1");
}

both_databases!(sqlite_identity, postgres_identity, identity);
fn identity(db: &mut Database) {
    user(db, 1, true, "admin");
    db.rejects("UPDATE users SET is_enabled=false WHERE id=1");
    db.rejects("DELETE FROM users WHERE id=1");
    db.rejects("UPDATE users SET role='user' WHERE id=1");
    db.rejects("INSERT INTO users SELECT 2,'other_admin',nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision FROM users WHERE id=1");
    user(db, 2, true, "user");
    for change in [
        "password_verifier=NULL",
        "password_verifier='invalid'",
        "credential_revision=0",
        "username='UPPER'",
        "nickname='　'",
        "id=3",
        "username='changed'",
        "role='manager'",
        "is_enabled=false",
    ] {
        db.rejects(&format!("UPDATE users SET {change} WHERE id=2"));
    }
    db.execute("UPDATE users SET username=username WHERE id=2");
    db.execute("UPDATE users SET role='manager',revision=1,credential_revision=2,credential_epoch='22222222-2222-2222-2222-222222222222' WHERE id=2");
    db.rejects("UPDATE users SET role='user',revision=2,credential_revision=3,credential_epoch='33333333-3333-3333-3333-333333333333',nickname='new' WHERE id=2");
    db.execute("UPDATE users SET is_enabled=false,credential_epoch='33333333-3333-3333-3333-333333333333' WHERE id=2");
    db.rejects("INSERT INTO users SELECT 3,'zero_epoch',nickname,true,0,1,1,'user',password_verifier,'00000000-0000-0000-0000-000000000000',1 FROM users WHERE id=2");
}

both_databases!(sqlite_totp, postgres_totp, totp);
fn totp(db: &mut Database) {
    user(db, 1, true, "user");
    user(db, 2, false, "user");
    let insert = format!(
        "INSERT INTO user_totp VALUES(1,{},{},'{}',0,1)",
        db.bytes(16),
        db.bytes(24),
        "a".repeat(64)
    );
    db.rejects(&insert.replace("VALUES(1,", "VALUES(2,"));
    db.execute(&insert);
    db.execute("UPDATE users SET is_enabled=false,credential_epoch='22222222-2222-2222-2222-222222222222' WHERE id=1");
    db.execute("UPDATE user_totp SET user_id=user_id WHERE user_id=1");
    db.execute(&format!(
        "UPDATE user_totp SET secret_ciphertext={},last_accepted_step=1 WHERE user_id=1",
        db.bytes(32)
    ));
    db.rejects("UPDATE user_totp SET user_id=2 WHERE user_id=1");
    db.rejects("UPDATE user_totp SET secret_nonce=NULL");
    db.execute("INSERT INTO user_totp_recovery_code VALUES(1,'01AB','synthetic-verifier-20')");
    db.rejects("INSERT INTO user_totp_recovery_code VALUES(1,'O0IL','synthetic-verifier-20')");
    db.rejects("DELETE FROM user_totp WHERE user_id=1");
    db.execute("DELETE FROM user_totp_recovery_code WHERE user_id=1; DELETE FROM user_totp WHERE user_id=1");
}

both_databases!(sqlite_key_secret, postgres_key_secret, key_secret);
fn key_secret(db: &mut Database) {
    key(db);
    user(db, 2, true, "user");
    db.execute("UPDATE api_key SET user_id=user_id,expires_at=0 WHERE id=10");
    db.rejects("UPDATE api_key SET user_id=2 WHERE id=10");
    // All seven partial combinations must fail, including SQL's NULL-unknown cases.
    for mask in 1..8 {
        let values = [
            if mask & 1 != 0 {
                db.bytes(16)
            } else {
                "NULL".into()
            },
            if mask & 2 != 0 {
                db.bytes(24)
            } else {
                "NULL".into()
            },
            if mask & 4 != 0 {
                format!("'{}'", "a".repeat(64))
            } else {
                "NULL".into()
            },
        ];
        let sql = format!(
            "UPDATE api_key_credential SET secret_ciphertext={},secret_nonce={},secret_key_fingerprint={} WHERE id=11",
            values[0], values[1], values[2]
        );
        if mask == 7 {
            db.execute(&sql);
        } else {
            db.rejects(&sql);
        }
    }
    db.rejects("UPDATE api_key_credential SET revoked_at=2 WHERE id=11");
    db.rejects("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(12,10,'other','mask',1)");
    db.execute("UPDATE api_key_credential SET revoked_at=2,api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_key_fingerprint=NULL WHERE id=11");
    db.execute("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(12,10,'synthetic-hash','mask',2)");
    db.check_foreign_keys();
}

both_databases!(
    sqlite_deferred_catalog_identity,
    postgres_deferred_catalog_identity,
    deferred_catalog_identity
);
fn deferred_catalog_identity(db: &mut Database) {
    model(db);
    db.rejects("INSERT INTO model_version_capability VALUES(201,'EMBEDDING')");
    db.rejects("UPDATE model_version SET public_name=public_name WHERE id=201");
    db.rejects("DELETE FROM provider_version WHERE id=101");
    db.execute(
        "INSERT INTO logical_model VALUES(500,501,'logical',NULL,0,NULL,1,1);
        INSERT INTO logical_model_version_capability VALUES(501,'CONVERSATION')",
    );
    db.rejects(
        "INSERT INTO logical_model_version VALUES(501,500,'logical',200,true,'FOLLOW_TARGET',1)",
    );
    db.execute(
        "INSERT INTO logical_model_version VALUES(501,500,'logical',200,true,'ALLOW_ONLY',1)",
    );
    db.check_foreign_keys();
    // A dangling current-version pointer is accepted only until the deferred check.
    db.execute(
        "SAVEPOINT dangling_pointer; UPDATE provider SET current_version_id=999 WHERE id=100",
    );
    if db.is_postgres() {
        assert!(db.try_execute("SET CONSTRAINTS ALL IMMEDIATE").is_err());
    } else {
        assert_ne!(
            db.text("SELECT CAST(count(*) AS TEXT) AS value FROM pragma_foreign_key_check"),
            "0"
        );
    }
    db.execute("ROLLBACK TO SAVEPOINT dangling_pointer; RELEASE SAVEPOINT dangling_pointer");
    db.check_foreign_keys();
}

both_databases!(
    sqlite_pricing_and_fx,
    postgres_pricing_and_fx,
    pricing_and_fx
);
fn pricing_and_fx(db: &mut Database) {
    prices(db);
    for payload in [
        "{}",
        "{\"standard\":{}}",
        "{\"standard\":null,\"scheduled\":null}",
        "[]",
    ] {
        db.rejects(&format!("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_payload,created_at) VALUES(302,300,200,'{payload}',1)"));
    }
    db.execute(
        "UPDATE rate_card_version SET cancelled_at=2,cancellation_reason='cancelled' WHERE id=301",
    );
    db.rejects("UPDATE rate_card_version SET cancelled_at=3 WHERE id=301");
    db.rejects("DELETE FROM rate_card_version WHERE id=301");
    db.rejects("INSERT INTO pricing_adjustment VALUES(401,200,'Overlap',NULL,1000,2,200,NULL,1)");
    db.execute("UPDATE pricing_adjustment SET stopped_at=10 WHERE id=400");
    db.rejects("UPDATE pricing_adjustment SET stopped_at=11 WHERE id=400");
    db.execute("INSERT INTO pricing_adjustment VALUES(401,200,'Full',NULL,1000,10,100,NULL,1)");
    db.rejects(
        "INSERT INTO pricing_adjustment VALUES(402,200,'Invalid',NULL,1000001,100,200,NULL,1)",
    );
    db.execute("INSERT INTO fx_rate_fact VALUES(1,'CNY',7,1,'MANUAL',NULL,'manual',1)");
    db.rejects("INSERT INTO fx_rate_fact VALUES(2,'USD',1,1,'MANUAL',NULL,'manual',2)");
    db.rejects("INSERT INTO fx_rate_fact VALUES(2,'CNY',7,0,'MANUAL',NULL,'manual',2)");
    db.rejects("UPDATE fx_rate_fact SET rate_numerator=rate_numerator");
    db.rejects("DELETE FROM fx_rate_fact");
    db.check_foreign_keys();
}

both_databases!(
    sqlite_wallet_and_plan,
    postgres_wallet_and_plan,
    wallet_and_plan
);
fn wallet_and_plan(db: &mut Database) {
    user(db, 1, true, "user");
    user(db, 2, true, "user");
    db.execute("INSERT INTO credit_account VALUES(1,'USD',-5,0,0,1); INSERT INTO credit_account VALUES(2,'USD',0,0,0,1)");
    db.rejects("UPDATE credit_account SET currency_code='CNY' WHERE user_id=1");
    db.execute("INSERT INTO credit_replenishment_plan_version VALUES(20,1,'FIXED_GRANT',10,5,'DAILY','UTC',1);
        INSERT INTO credit_replenishment_plan VALUES(1,20,0,true,NULL,NULL,1,1)");
    db.check_foreign_keys();
    db.rejects("UPDATE credit_replenishment_plan SET enabled=false,next_scheduled_at=2");
    db.rejects("UPDATE credit_replenishment_plan_version SET amount_picos=11");
    db.execute("INSERT INTO credit_replenishment_cycle VALUES(30,1,20,'DAILY:2026-11-07',-5,'PLAN_ENABLED',1)");
    db.rejects("INSERT INTO credit_replenishment_cycle VALUES(31,1,20,'DAILY:2026-11-07',-5,'SCHEDULED',2)");
    db.rejects("INSERT INTO credit_transaction VALUES(40,2,'PERIODIC_GRANT',10,NULL,NULL,30,1)");
    db.execute("INSERT INTO credit_transaction VALUES(40,1,'PERIODIC_GRANT',10,NULL,NULL,30,1)");
    db.rejects("INSERT INTO credit_transaction VALUES(41,1,'PERIODIC_GRANT',10,NULL,NULL,30,1)");
    db.rejects("INSERT INTO credit_transaction VALUES(41,1,'OPENING_GRANT',0,NULL,NULL,NULL,1)");
    db.rejects("UPDATE credit_transaction SET amount_picos=amount_picos");
    db.rejects("DELETE FROM credit_replenishment_cycle");
    db.check_foreign_keys();
}

both_databases!(
    sqlite_evidence_references,
    postgres_evidence_references,
    evidence_references
);
fn evidence_references(db: &mut Database) {
    prices(db);
    record(db, true);
    db.execute("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,call_count,usage_flags,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,rate_card_version_id,pricing_adjustment_id)
        VALUES(1000,0,'SEARCH',2,524288,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{}','{}',301,400)");
    db.check_foreign_keys();
    db.rejects("DELETE FROM pricing_adjustment WHERE id=400");
    db.rejects("UPDATE request_record_data SET request_record_id=request_record_id");
    db.rejects("DELETE FROM request_record_tool");
    db.rejects("UPDATE request_record SET status=status");
    db.rejects("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,rate_card_version_id)
        VALUES(1000,1,'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{}','{}',999)");
    db.rejects("INSERT INTO request_record_tool(request_record_id,tool_ordinal,tool_kind,pricing_status,cost_status,wallet_settlement_status,detail_json,billing_json,pricing_adjustment_id)
        VALUES(1000,1,'SEARCH','NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','{}','{}',999)");
}

both_databases!(
    sqlite_artifact_and_sensitive,
    postgres_artifact_and_sensitive,
    artifact_and_sensitive
);
fn artifact_and_sensitive(db: &mut Database) {
    record(db, false);
    db.execute(&format!("INSERT INTO request_artifact VALUES(1000,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',10,10,NULL,NULL,'JSON','IDENTITY',0,0,'{0}','{0}')", "a".repeat(64)));
    db.execute("UPDATE request_artifact SET object_state=object_state,object_state_updated_at=object_state_updated_at");
    db.rejects("UPDATE request_artifact SET object_state_updated_at=11");
    db.rejects("UPDATE request_artifact SET captured_at=9");
    db.execute("UPDATE request_artifact SET object_state='MISSING',object_state_updated_at=10");
    db.rejects("UPDATE request_artifact SET object_state='PRESENT',object_state_updated_at=9");
    db.execute("INSERT INTO request_sensitive_content_summary VALUES(1000,'{\"request_id\":\"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa\",\"user_id\":1}')");
    db.rejects("UPDATE request_sensitive_content_summary SET summary_payload=summary_payload");
    db.execute("DELETE FROM request_sensitive_content_summary");
    db.rejects("INSERT INTO request_sensitive_content_summary VALUES(1000,'{\"request_id\":\"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa\",\"user_id\":2}')");
    db.execute(&format!(
        "INSERT INTO user_sensitive_content_policy VALUES(1,1,{},{},'{}',1,1)",
        db.bytes(16),
        db.bytes(24),
        "a".repeat(64)
    ));
    db.execute(&format!(
        "UPDATE user_sensitive_content_policy SET ciphertext={}",
        db.bytes(32)
    ));
    db.rejects("UPDATE user_sensitive_content_policy SET policy_revision=3");
    db.execute("UPDATE user_sensitive_content_policy SET policy_revision=2,updated_at=2");
    db.check_foreign_keys();
}

both_databases!(
    sqlite_patch_and_audit,
    postgres_patch_and_audit,
    patch_and_audit
);
fn patch_and_audit(db: &mut Database) {
    model(db);
    db.execute("INSERT INTO request_patch_variant(id,provider_id,request_contract,model_id,current_version_id,current_suffix,revision,deleted_at,created_at,updated_at) VALUES(600,100,'CONVERSATION',NULL,601,'suffix',0,NULL,1,1)");
    db.rejects(
        "INSERT INTO request_patch_variant_version VALUES(601,600,'suffix',false,true,'[]',1)",
    );
    db.rejects(
        "INSERT INTO request_patch_variant_version VALUES(601,600,'suffix',true,true,'{}',1)",
    );
    db.execute(
        "INSERT INTO request_patch_variant_version VALUES(601,600,'suffix',true,true,'[]',1)",
    );
    db.rejects("UPDATE request_patch_variant SET created_at=2,updated_at=2");
    db.rejects("UPDATE request_patch_variant_version SET rules_payload=rules_payload");
    db.execute("INSERT INTO operation_audit VALUES(1,1,999,'USER_CREATE','SUCCESS','USER',1,'{}')");
    db.rejects("UPDATE operation_audit SET detail_json=detail_json");
    db.rejects("DELETE FROM operation_audit");
    db.rejects("INSERT INTO operation_audit VALUES(2,1,999,'USER_CREATE','SUCCESS','USER',1,'[]')");
    db.rejects("INSERT INTO operation_audit(occurred_at,actor_user_id,operation_kind,result,target_kind,detail_json) VALUES(1,999,'USER_CREATE','SUCCESS','USER','{}')");
    db.check_foreign_keys();
}
