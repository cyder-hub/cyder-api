//! Step 27 source and step 28 acceptance fixtures. Never opens an operator DB.
#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod phase1;

use cyder_database::{Phase1MigrationFailure, TestDatabase};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[test]
fn phase1_manifest_defines_complete_target_and_separate_data_actions() {
    let manifest: Value = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase1/target-manifest.json"
    ))
    .unwrap();
    let tables = manifest["tables"].as_object().unwrap();
    assert_eq!(tables.len(), 73);
    assert_eq!(
        tables
            .values()
            .map(|t| t["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    let names = |key: &str| {
        manifest[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<BTreeSet<_>>()
    };
    let removed = names("removed_tables");
    let reset = names("reset_tables");
    assert_eq!(removed.len(), 14);
    assert_eq!(
        names("added_tables"),
        BTreeSet::from(["system_setting", "user_admission_policy"])
    );
    assert_eq!(reset.len(), 27);
    assert!(removed.is_disjoint(&reset));
    assert!(reset.iter().all(|n| tables.contains_key(*n)));
    for n in [
        "credit_account",
        "credit_balance_projection",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "operation_audit",
        "operation_audit_stage",
        "operations_notification_outbox",
        "fx_rate_fact",
    ] {
        assert!(!reset.contains(n));
    }
    let mut conn = SqliteConnection::establish(":memory:").unwrap();
    for kind in ["table", "index", "trigger"] {
        for target in tables.values() {
            for object in target["objects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["type"] == kind)
            {
                conn.batch_execute(object["sql"].as_str().unwrap()).unwrap();
            }
        }
    }
    #[derive(QueryableByName)]
    struct Column {
        #[diesel(sql_type=Text)]
        name: String,
        #[diesel(sql_type=BigInt)]
        nullable: i64,
        #[diesel(sql_type=BigInt)]
        pk_position: i64,
    }
    for (name, table) in tables {
        let actual=diesel::sql_query(format!("SELECT name,CAST(\"notnull\"=0 AND pk=0 AS BIGINT) AS nullable,CAST(pk AS BIGINT) AS pk_position FROM pragma_table_info('{name}') ORDER BY cid")).load::<Column>(&mut conn).unwrap();
        let expected = table["columns"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "{name}");
        for (a, e) in actual.iter().zip(expected) {
            assert_eq!(a.name, e["name"].as_str().unwrap(), "{name}");
            assert_eq!(
                a.nullable != 0,
                e["nullable"].as_bool().unwrap(),
                "{name}.{}",
                a.name
            );
            assert_eq!(
                a.pk_position,
                e["pk_position"].as_i64().unwrap(),
                "{name}.{}",
                a.name
            );
        }
        for fk in table["fks"].as_array().unwrap() {
            assert!(tables.contains_key(fk["target"].as_str().unwrap()));
        }
    }
    // These are schema specification checks, not claims that migration 28 ran.
    assert!(
        conn.batch_execute("INSERT INTO system_setting VALUES('unknown','null',1,0,0)")
            .is_err()
    );
    assert!(
        conn.batch_execute("INSERT INTO system_setting VALUES('user.max_keys_per_user','0',1,0,0)")
            .is_err()
    );
    assert!(
        conn.batch_execute("INSERT INTO system_setting VALUES('user.default_group_id','-1',1,0,0)")
            .is_err()
    );
    conn.batch_execute("INSERT INTO system_setting VALUES('user.max_keys_per_user','5',1,0,0),('user.default_group_id','null',1,0,0)").unwrap();
    assert!(
        conn.batch_execute(
            "INSERT INTO pricing_adjustment VALUES(1,1,'bad',NULL,10000001,2,3,NULL,1)"
        )
        .is_err()
    );
}

#[test]
fn phase1_historical_migration_assets_remain_frozen() {
    let assets: Value = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase1/source-migrations.json"
    ))
    .unwrap();
    assert_eq!(assets.as_array().unwrap().len(), 27);
    for pair in assets.as_array().unwrap() {
        for backend in ["sqlite", "postgres"] {
            let asset = &pair[backend];
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(asset["path"].as_str().unwrap());
            let digest = format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()));
            assert_eq!(digest, asset["sha256"].as_str().unwrap());
        }
    }
}

#[test]
fn phase1_historical_read_snapshots_remain_frozen_and_test_only() {
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(include_bytes!(
                "fixtures/database_refactor_phase1/retired-notification-source27.json"
            ))
        ),
        "ef61a4d824dd504a23d33330088efb2ab51940ed4d499c8d8a7ce87d5e1db5fe",
        "the retired notification fixture is the original repository's stored bytes"
    );
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/test_support/source27");
    let files: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(root.join("source-sha256.json")).unwrap())
            .unwrap();
    for (original, digest) in files {
        let relative = original.strip_prefix("crates/database/src/").unwrap();
        let relative = match relative {
            "query_v2.rs" => "query_v2/mod.rs",
            "statistics.rs" => "statistics/mod.rs",
            other => other,
        };
        let source = std::fs::read_to_string(root.join(relative))
            .unwrap()
            .replace("source27_query_v2", "query_v2")
            .replace("source27_statistics", "statistics");
        assert_eq!(
            format!("{:x}", Sha256::digest(source.as_bytes())),
            digest,
            "{original}"
        );
    }
    let lib = include_str!("../src/lib.rs");
    assert!(lib.contains("#[cfg(any(test, feature = \"test-support\"))]\n#[rustfmt::skip]\n#[path = \"test_support/source27/query_v2/mod.rs\"]"));
    assert!(lib.contains("#[cfg(any(test, feature = \"test-support\"))]\n#[rustfmt::skip]\n#[path = \"test_support/source27/statistics/mod.rs\"]"));
}

#[test]
fn phase1_current_diesel_schemas_match_the_independent_manifest() {
    let manifest: Value = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase1/target-manifest.json"
    ))
    .unwrap();
    for (backend, schema) in [
        ("sqlite", include_str!("../src/schema/source28_sqlite.rs")),
        (
            "postgres",
            include_str!("../src/schema/source28_postgres.rs"),
        ),
    ] {
        let mut tables = std::collections::BTreeMap::new();
        for block in schema.split("diesel::table! {").skip(1) {
            let name = block.trim_start().split_whitespace().next().unwrap();
            let body = block.split_once('{').unwrap().1.split('}').next().unwrap();
            let cols = body
                .lines()
                .filter_map(|line| {
                    line.trim()
                        .strip_suffix(',')
                        .and_then(|line| line.split_once(" -> "))
                })
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect::<Vec<_>>();
            tables.insert(name, cols);
        }
        assert_eq!(tables.len(), 73, "{backend}");
        for (name, t) in manifest["tables"].as_object().unwrap() {
            let expected = t["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    let base = match c["diesel_type"].as_str().unwrap() {
                        "Int8" | "BigInt" => "BigInt",
                        "Int4" | "Integer" => "Integer",
                        "Int2" => "SmallInt",
                        "Bytea" if backend == "sqlite" => "Binary",
                        s => s,
                    };
                    let typ = if c["nullable"].as_bool().unwrap() {
                        format!("Nullable<{base}>")
                    } else {
                        base.into()
                    };
                    (c["name"].as_str().unwrap().to_string(), typ)
                })
                .collect::<Vec<_>>();
            assert_eq!(tables[name.as_str()], expected, "{backend}.{name}");
        }
    }
}

#[tokio::test]
async fn sqlite_current_28_real_startup_accepts_source_prefix_and_refuses_invalid_registration() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-current-entry.sqlite").await;
    // The empty historical16 fixture exercises the previously supported prefix.
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    let data = phase1::source_fingerprints(&db);
    assert_eq!(data.len(), 73);
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT MAX(version) AS value FROM __diesel_schema_migrations"
        ),
        ["20261014120000"]
    );
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), data);
    db.execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20261012090000'")
        .await
        .unwrap();
    assert!(
        db.upgrade_to_phase1_boundary_for_test()
            .unwrap_err()
            .contains("non-contiguous")
    );
    assert_eq!(phase1::source_fingerprints(&db), data);
    db.execute_batch("INSERT INTO __diesel_schema_migrations(version) VALUES('20261012090000'),('99999999999999')").await.unwrap();
    let invalid = phase1::rows(
        &db,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert!(
        db.upgrade_to_phase1_boundary_for_test()
            .unwrap_err()
            .contains("unknown")
    );
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version"
        ),
        invalid
    );
    assert_eq!(phase1::source_fingerprints(&db), data);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_empty_source_is_pinned_to_27() {
    let db = TestDatabase::new_sqlite_facts_only27("phase1-empty.sqlite").await;
    phase1::assert_source27(&db);
    let before = phase1::source_fingerprints(&db);
    db.upgrade_to_facts_only27_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), before);
    phase1::export_source_catalog(&db);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_28_empty_database_reaches_exact_target_and_restart_is_read_only() {
    let db =
        TestDatabase::new_sqlite_phase1_for_test("phase1-current.sqlite", 1_800_000_000_000).await;
    let graph = phase1::source_fingerprints(&db);
    assert_eq!(graph.len(), 73);
    assert_eq!(
        graph
            .values()
            .map(|v| v["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    assert_eq!(
        graph
            .values()
            .map(|v| v["columns"].as_array().unwrap().len())
            .max(),
        Some(27)
    );
    let versions = phase1::rows(
        &db,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 28);
    assert_eq!(versions.last().unwrap(), "20261014120000");
    assert!(
        !db.apply_phase1_sqlite_for_test(1_800_000_000_001, Phase1MigrationFailure::None)
            .unwrap()
    );
    assert_eq!(phase1::source_fingerprints(&db), graph);
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
        ),
        ["0"]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_28_nonempty_upgrade_preserves_configuration_and_resets_only_approved_data() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-upgrade.sqlite").await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.apply_phase1_sqlite_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
            .unwrap()
    );
    let after = phase1::source_fingerprints(&db);
    assert_eq!(after.len(), 73);
    let manifest: Value = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase1/target-manifest.json"
    ))
    .unwrap();
    for table in manifest["reset_tables"].as_array().unwrap() {
        assert_eq!(after[table.as_str().unwrap()]["rows"], 0, "{table}");
    }
    for table in [
        "credit_account",
        "credit_replenishment_plan_version",
        "operation_audit",
        "operation_audit_stage",
        "operations_event",
        "operations_event_stage",
        "operations_notification_settings",
        "operations_notification_gate",
        "operations_notification_admission",
        "operations_notification_outbox",
        "operations_notification_attempt",
        "fx_rate_source_state",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(before[table], after[table], "retained {table}");
    }
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_balance_projection WHERE available_amount_picos<>0 OR consumed_amount_picos<>0 OR unknown_exposure_count<>0"
        ),
        ["0"]
    );
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan WHERE enabled OR next_scheduled_at IS NOT NULL"
        ),
        ["0"]
    );
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM model_billing_profile_version WHERE accounting_mode<>'VALUATION_ONLY' OR rate_card_id IS NOT NULL"
        ),
        ["0"]
    );
    assert!(
        !db.apply_phase1_sqlite_for_test(1_800_000_000_010, Phase1MigrationFailure::None)
            .unwrap()
    );
    assert_eq!(phase1::source_fingerprints(&db), after);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_28_upgrade_preserves_empty_provider_mask_segments() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-short-provider-masks.sqlite").await;
    assert_empty_provider_mask_segments_survive_upgrade(db).await;
}

async fn assert_empty_provider_mask_segments_survive_upgrade(db: TestDatabase) {
    phase1::seed_source27(&db).await;
    let mut expected = Vec::new();
    // Source27's Provider display rule produced ("", "") for "x" and
    // ("x", "") for "xy". Preserve these saved segments without decrypting.
    for (index, (prefix, suffix, mask)) in [
        ("", "", "****"),
        ("x", "", "x****"),
        ("秘", "", "秘****"),
        ("", "z", "****z"),
    ]
    .into_iter()
    .enumerate()
    {
        for deleted in [false, true] {
            let id = 12000 + index * 2 + usize::from(deleted);
            db.execute_batch(format!(
                "INSERT INTO provider_credential(id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form) SELECT {id},provider_id,description,'{prefix}','{suffix}',secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form FROM provider_credential WHERE id=60;"
            ))
            .await
            .unwrap();
            if deleted {
                db.execute_batch(format!(
                    "UPDATE provider_credential SET is_enabled=FALSE,deleted_at=1234,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id={id};"
                ))
                .await
                .unwrap();
            }
            expected.push(format!("{id}:{mask}"));
        }
    }
    phase1::assert_source27(&db);
    let retained = "SELECT CAST(id AS TEXT)||':'||CAST(provider_id AS TEXT)||':'||credential_form||':'||COALESCE(description,'~')||':'||COALESCE(CAST(secret_ciphertext AS TEXT),'~')||':'||COALESCE(CAST(secret_nonce AS TEXT),'~')||':'||COALESCE(CAST(secret_format_version AS TEXT),'~')||':'||COALESCE(secret_key_fingerprint,'~')||':'||COALESCE(secret_hmac,'~')||':'||CAST(is_enabled AS TEXT)||':'||COALESCE(CAST(deleted_at AS TEXT),'~')||':'||CAST(created_at AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM provider_credential WHERE id BETWEEN 12000 AND 12007 ORDER BY id";
    let before = phase1::rows(&db, retained);
    assert_eq!(before.len(), 8);

    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(id AS TEXT)||':'||key_mask AS value FROM provider_credential WHERE id BETWEEN 12000 AND 12007 ORDER BY id"
        ),
        expected
    );
    assert_eq!(phase1::rows(&db, retained), before);
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT MAX(version) AS value FROM __diesel_schema_migrations"
        ),
        ["20261014120000"]
    );
    let target = phase1::source_fingerprints(&db);
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), target);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_28_all_five_failures_restore_source_and_allow_old_contract_writes() {
    for fault in [
        Phase1MigrationFailure::AfterPreparation,
        Phase1MigrationFailure::AfterHistoryClear,
        Phase1MigrationFailure::AfterConfigCopy,
        Phase1MigrationFailure::BeforeConstraintsRestore,
        Phase1MigrationFailure::BeforeRegistration,
    ] {
        let db = TestDatabase::new_sqlite_source16_default("phase1-rollback.sqlite").await;
        phase1::seed_source27(&db).await;
        phase1::seed_conversion_timeline(&db).await;
        let before = phase1::source_fingerprints(&db);
        let catalog = phase1::rows(
            &db,
            "SELECT type||':'||name||':'||tbl_name||':'||COALESCE(sql,'') AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
        );
        let markers = phase1::rows(
            &db,
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
        );
        let error = db
            .apply_phase1_sqlite_for_test(1_800_000_000_000, fault)
            .unwrap_err();
        assert!(error.contains("fault injection"), "{fault:?}: {error}");
        assert_eq!(phase1::source_fingerprints(&db), before, "{fault:?}");
        assert_eq!(
            phase1::rows(
                &db,
                "SELECT type||':'||name||':'||tbl_name||':'||COALESCE(sql,'') AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name"
            ),
            catalog,
            "{fault:?}"
        );
        assert_eq!(
            phase1::rows(
                &db,
                "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version"
            ),
            markers
        );
        phase1::assert_source27(&db);
        // A fresh runtime connection still supports the old policy and protects
        // immutable historical configuration after the owned connection exits.
        db.execute_batch(
            "UPDATE user_key_policy SET max_keys_per_user=9,revision=revision+1 WHERE id=1;",
        )
        .await
        .unwrap();
        assert!(
            db.execute_batch("UPDATE provider_version SET name='illegal history change';")
                .await
                .is_err()
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_28_restart_refuses_changed_catalog_and_down_refuses_lossy_restore() {
    let db =
        TestDatabase::new_sqlite_phase1_for_test("phase1-catalog-guard.sqlite", 1_800_000_000_000)
            .await;
    let before = phase1::source_fingerprints(&db);
    let mut conn = SqliteConnection::establish(db.database_url()).unwrap();
    let down = include_str!(
        "../migrations/sqlite_r102/2026-10-14-120000_database_refactor_phase1/down.sql"
    );
    assert!(
        conn.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(down))
            .is_err()
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    conn.batch_execute("DROP INDEX uq_rate_card_effective_live")
        .unwrap();
    assert!(
        db.apply_phase1_sqlite_for_test(1_800_000_000_001, Phase1MigrationFailure::None)
            .unwrap_err()
            .contains("catalog definition mismatch")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_28_constraints_reject_wrong_owners_calendar_bindings_and_history_changes() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-constraints.sqlite").await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    db.apply_phase1_sqlite_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
        .unwrap();
    assert_phase1_constraints_and_restart(db).await;
}

enum ProbeConnection {
    Sqlite(SqliteConnection),
    Postgres(PgConnection),
}
impl ProbeConnection {
    fn batch_execute(&mut self, sql: &str) -> Result<(), diesel::result::Error> {
        match self {
            Self::Sqlite(c) => c.batch_execute(sql),
            Self::Postgres(c) => {
                c.batch_execute(&sql.replace("zeroblob(32)", "decode(repeat('00',32),'hex')"))
            }
        }
    }
}
async fn assert_phase1_constraints_and_restart(db: TestDatabase) {
    let postgres = db.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres;
    let mut conn = if postgres {
        ProbeConnection::Postgres(PgConnection::establish(db.database_url()).unwrap())
    } else {
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        c.batch_execute("PRAGMA foreign_keys=ON;").unwrap();
        ProbeConnection::Sqlite(c)
    };
    // Positive, retained parent identities and newly allocated probe identities;
    // these SQL probes do not stand in for the later Evidence V21 Writer tests.
    conn.batch_execute("BEGIN;
INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(11001,42,22,'COST_ONLY',400,1800000000000);
INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(11020,11021,'probe-owner','Probe owner',1,1,1);
INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) SELECT 11021,11020,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json FROM provider_version WHERE provider_id=1 LIMIT 1;
INSERT INTO provider_credential(id,provider_id,description,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form,revision) SELECT 11022,11020,description,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form,revision FROM provider_credential WHERE id=60;
INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) SELECT 11040,user_id,name,TRUE,1,1,1 FROM api_key WHERE id=90;
COMMIT;").unwrap();
    let record = "INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT 11000,'phase1-schema-probe',u.id,u.username,k.id,92,'CONVERSATION','OPENAI','scheduled-model','PHYSICAL','BASE','SUCCESS','UPSTREAM','body_started',1800000000000,1800000000001,1,21,zeroblob(32),zeroblob(32) FROM api_key k JOIN users u ON u.id=k.user_id WHERE k.id=90";
    assert!(
        conn.batch_execute(&record.replace(",92,'CONVERSATION'", ",62,'CONVERSATION'"))
            .is_err()
    );
    assert!(
        conn.batch_execute(&record.replace(",21,zeroblob(32)", ",20,zeroblob(32)"))
            .is_err()
    );
    conn.batch_execute(record).unwrap();
    let missing_branch = conn.batch_execute("INSERT INTO rate_card_version(id,rate_card_id,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,created_at) VALUES(11070,400,1800000000000,4,'{}',NULL,zeroblob(32),1800000000000)").unwrap_err();
    assert!(
        missing_branch
            .to_string()
            .to_ascii_lowercase()
            .contains("check constraint"),
        "{missing_branch}"
    );
    conn.batch_execute("INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) SELECT 11000,0,'PRIMARY','CONVERSATION',m.provider_id,p.current_version_id,m.id,m.current_version_id,m.current_public_name,mv.upstream_model_name,42,11001,'GENERIC','FINAL' FROM model m JOIN model_version mv ON mv.id=m.current_version_id JOIN provider p ON p.id=m.provider_id WHERE m.id=22;").unwrap();
    let legacy_mode = conn.batch_execute("INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene) VALUES(11000,0,'RATED','FREE','CONVERSATION')").unwrap_err();
    assert!(
        legacy_mode
            .to_string()
            .to_ascii_lowercase()
            .contains("check constraint"),
        "{legacy_mode}"
    );
    conn.batch_execute("INSERT INTO cost_fact VALUES(11000,7,'RATED',1800000000000,zeroblob(32),zeroblob(32),1800000000001);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile) VALUES(11000,0,'RATED','COST_ONLY','CONVERSATION','USD',100,100,400,401,'DEFAULT');").unwrap();
    let calendar_ref = "INSERT INTO cost_component_schedule_ref SELECT 11000,0,400,401,500,501,canonical_sha256,TRUE FROM pricing_schedule_version WHERE id=501";
    assert!(conn.batch_execute("INSERT INTO cost_component_schedule_ref SELECT 11000,0,400,401,10000,10001,canonical_sha256,TRUE FROM pricing_schedule_version WHERE id=10001").is_err());
    assert!(
        conn.batch_execute(&calendar_ref.replace("canonical_sha256,TRUE", "zeroblob(32),TRUE"))
            .is_err()
    );
    conn.batch_execute(calendar_ref).unwrap();
    conn.batch_execute("INSERT INTO pricing_adjustment VALUES(11060,22,'bounded adjustment',NULL,1000000,1800000000000,1800000001000,NULL,1800000000000)").unwrap();
    let channel = "INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes) SELECT 11000,1,current_version_id,v.channel_type,'chat.completions','CHAT_COMPLETIONS',6,'PROTOCOL_MATCH',60,'API_KEY','POST','https://synthetic.invalid/chat',FALSE,30 FROM provider p JOIN provider_version v ON v.id=p.current_version_id WHERE p.id=1";
    assert!(
        conn.batch_execute(&channel.replace(",60,'API_KEY'", ",11022,'API_KEY'"))
            .is_err()
    );
    conn.batch_execute(channel).unwrap();
    for illegal in [
        "UPDATE provider_version SET config_json='{}'",
        "DELETE FROM provider_version",
        "UPDATE provider_credential SET provider_id=11020 WHERE id=60",
        "DELETE FROM provider_credential WHERE id=60",
        "UPDATE model_version SET public_name='illegal'",
        "UPDATE model_billing_profile_version SET accounting_mode='VALUATION_ONLY' WHERE id=11001",
        "DELETE FROM model_billing_profile_version WHERE id=11001",
        "UPDATE rate_card_version SET pricing_payload='{}' WHERE id=401",
        "DELETE FROM rate_card_version WHERE id=401",
        "UPDATE pricing_schedule_version SET schedule_payload='{}' WHERE id=501",
        "DELETE FROM pricing_schedule_version WHERE id=501",
        "UPDATE request_record SET status='ERROR' WHERE record_id=11000",
        "DELETE FROM request_record WHERE record_id=11000",
        "UPDATE cost_fact SET status='UNRATED' WHERE request_record_id=11000",
        "DELETE FROM cost_fact WHERE request_record_id=11000",
        "UPDATE cost_component_schedule_ref SET matched=FALSE WHERE request_record_id=11000",
        "DELETE FROM cost_component_schedule_ref WHERE request_record_id=11000",
        "UPDATE cost_component SET billing_mode='FREE' WHERE request_record_id=11000",
        "UPDATE pricing_adjustment SET factor_ppm=1 WHERE id=11060",
        "UPDATE pricing_adjustment SET stopped_at=1799999999999 WHERE id=11060",
        "INSERT INTO user_admission_policy VALUES(-1,1,1,1,1,1)",
        "UPDATE system_setting SET value_json='0' WHERE setting_key='user.max_keys_per_user'",
        "INSERT INTO pricing_schedule(id,name,revision,created_at,updated_at) SELECT 11050,name,1,1,1 FROM pricing_schedule WHERE id=500",
    ] {
        assert!(
            conn.batch_execute(illegal).is_err(),
            "accepted illegal SQL: {illegal}"
        );
    }
    conn.batch_execute("UPDATE pricing_adjustment SET stopped_at=1800000000001 WHERE id=11060")
        .unwrap();
    assert!(
        conn.batch_execute("UPDATE pricing_adjustment SET stopped_at=1800000000002 WHERE id=11060")
            .is_err()
    );
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id=11000"
        ),
        ["1"]
    );
    let before = phase1::source_fingerprints(&db);
    db.execute_batch("UPDATE credit_balance_projection SET available_amount_picos=1234567,revision=revision+1 WHERE credit_account_id=91; UPDATE credit_replenishment_plan SET enabled=TRUE,next_scheduled_at=1800000001000,revision=revision+1 WHERE id=700;").await.unwrap();
    let populated = phase1::source_fingerprints(&db);
    assert_ne!(
        populated["credit_balance_projection"],
        before["credit_balance_projection"]
    );
    let repeated = if postgres {
        db.apply_phase1_postgres_for_test(1_800_000_000_020, Phase1MigrationFailure::None)
    } else {
        db.apply_phase1_sqlite_for_test(1_800_000_000_020, Phase1MigrationFailure::None)
    };
    assert!(!repeated.unwrap());
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), populated);
    if !postgres {
        assert_eq!(
            phase1::rows(
                &db,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
            ),
            ["0"]
        );
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_empty_has_only_default_settings_and_no_writes() {
    let db = TestDatabase::new_sqlite_facts_only27("phase1-prepare-empty.sqlite").await;
    let before = phase1::source_fingerprints(&db);
    let report = db
        .prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
        .unwrap();
    assert_eq!(report["cleanup"].as_array().unwrap().len(), 27);
    assert_eq!(report["temporary_tables"], 55);
    assert_eq!(report["settings"].as_array().unwrap().len(), 2);
    assert!(report["settings"].as_array().unwrap().iter().any(|s| {
        s.as_str()
            .unwrap()
            .starts_with("user.max_keys_per_user:5:1:")
    }));
    assert!(report["settings"].as_array().unwrap().iter().any(|s| {
        s.as_str()
            .unwrap()
            .starts_with("user.default_group_id:null:1:")
    }));
    assert!(report["profiles"].as_array().unwrap().is_empty());
    assert!(report["sessions"].as_array().unwrap().is_empty());
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_maps_identity_times_limits_and_resets_exactly() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-prepare.sqlite").await;
    phase1::seed_source27(&db).await;
    db.execute_batch("UPDATE users SET rate_limit_rpm=13,max_concurrent_requests=7 WHERE username='chen'; UPDATE credit_balance_projection SET revision=9223372036854775807 WHERE credit_account_id=80; INSERT INTO credit_replenishment_plan(id,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at) VALUES(9700,80,6,FALSE,NULL,1,1); INSERT INTO credit_replenishment_plan_version(id,plan_id,version_no,schema_version,mode,amount_picos,cap_amount_picos,interval_kind,timezone,effective_from,created_at) VALUES(9701,9700,1,1,'TOP_UP_TO',1000000,NULL,'DAILY','UTC',1,1); BEGIN; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(9702,1,9703,'phase1-required-scenes',0,1,1); INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(9703,9702,1,1,'phase1-required-scenes','fixture-upstream',TRUE,TRUE,1); INSERT INTO model_version_capability VALUES(9703,'CONVERSATION'),(9703,'CONVERSATION_IMAGE_OUTPUT'),(9703,'COUNT_TOKENS'); COMMIT;").await.unwrap();
    let before = phase1::source_fingerprints(&db);
    let user=phase1::rows(&db,"SELECT CAST(id AS TEXT)||':13:7:1:'||CAST(created_at AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM users WHERE username='chen'")[0].clone();
    let report = db
        .prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
        .unwrap();
    assert_eq!(report["opaque_preservation_mismatches"], 0);
    assert_eq!(report["retained_counts"].as_object().unwrap().len(), 46);
    assert_eq!(
        report["retained_counts"]["operations_notification_outbox"],
        3
    );
    assert_eq!(report["retained_counts"]["operation_audit"], 1);
    assert_eq!(report["retained_counts"]["user_totp_recovery_code"], 1);
    assert!(
        report["admission"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == &user)
    );
    assert!(
        report["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "9502:1700000000000:1700000100000:1900000000000:1950000000000:~:2")
    );
    assert!(report["sessions"].as_array().unwrap().iter().any(
        |v| v == "9503:1700000000000:1700000100000:1900000000000:1950000000000:1750000000000:1"
    ));
    assert!(report["totp"].as_array().unwrap().iter().any(|v| {
        v.as_str()
            .unwrap()
            .ends_with(":1600000000000:123456:USER_V1")
    }));
    assert!(
        report["settings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "user.max_keys_per_user:8:1:4:2000")
    );
    assert!(
        report["settings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "user.default_group_id:9500:1:7:2000")
    );
    assert!(
        report["key_masks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "62:cyde****a062:20")
    );
    assert!(
        report["provider_masks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "3:upstream****u003:1")
    );
    assert!(
        report["balances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "80:9223372036854775807:0:0:0:20")
    );
    assert!(
        report["plans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "700:0:~:1:1800000000000")
    );
    assert!(
        report["plans"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "9700:0:~:6:1")
    );
    let new_profiles = report["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v.as_str().unwrap().contains(":9702:"))
        .collect::<Vec<_>>();
    assert_eq!(
        new_profiles.len(),
        2,
        "image-output capability adds no independent scene"
    );
    for profile in report["profiles"].as_array().unwrap() {
        assert!(
            profile
                .as_str()
                .unwrap()
                .contains(":VALUATION_ONLY:~:1800000000000:")
        );
    }
    let order = report["cleanup"].as_array().unwrap();
    let position = |t: &str| order.iter().position(|v| v == t).unwrap();
    assert!(position("cost_component_schedule_ref") < position("cost_component"));
    assert!(position("cost_component") < position("cost_fact"));
    assert!(position("cost_fact") < position("request_record"));
    assert!(report["protections"].as_array().unwrap().len() > 30);
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_rejects_noncontiguous_source_markers() {
    let db = TestDatabase::new_sqlite_facts_only27("phase1-prepare-chain.sqlite").await;
    db.execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20260928120000'")
        .await
        .unwrap();
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
            .unwrap_err()
            .contains("non-contiguous")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_failure_and_id_collision_roll_back_source() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-prepare-failure.sqlite").await;
    phase1::seed_source27(&db).await;
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(
            1_800_000_000_000,
            Phase1MigrationFailure::AfterPreparation,
            None
        )
        .unwrap_err()
        .contains("fault injection")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, Some(33))
            .unwrap_err()
            .contains("ID collision")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    phase1::assert_source27(&db);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_refuses_auth_time_and_changed_revision_overflow() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-prepare-overflow.sqlite").await;
    phase1::seed_source27(&db).await;
    db.execute_batch("UPDATE user_auth_session SET idle_expires_at=9223372036854776,absolute_expires_at=9223372036854776 WHERE id=9502").await.unwrap();
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
            .unwrap_err()
            .contains("overflows milliseconds")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.execute_batch("UPDATE user_auth_session SET idle_expires_at=1900000000,absolute_expires_at=1950000000 WHERE id=9502; UPDATE credit_balance_projection SET revision=9223372036854775807 WHERE credit_account_id=91").await.unwrap();
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
            .unwrap_err()
            .contains("revision is negative or overflows")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_refuses_unapproved_reference_into_reset_set() {
    let db = TestDatabase::new_sqlite_facts_only27("phase1-prepare-new-ref.sqlite").await;
    db.execute_batch("DROP TABLE user_group_member; CREATE TABLE user_group_member(user_id INTEGER NOT NULL,group_id INTEGER NOT NULL,created_at INTEGER NOT NULL,PRIMARY KEY(user_id,group_id),FOREIGN KEY(user_id) REFERENCES users(id),FOREIGN KEY(group_id) REFERENCES user_group(id),FOREIGN KEY(group_id) REFERENCES request_record(record_id));").await.unwrap();
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
            .unwrap_err()
            .contains("unapproved reference")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_preparation_refuses_broken_key_pointer_without_selecting_max() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-prepare-pointer.sqlite").await;
    phase1::seed_source27(&db).await;
    // Malformed historical input is deliberately installed through the
    // connection-owned fixture API; production constraints stay enabled.
    let mut fixture =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    fixture.batch_execute("PRAGMA foreign_keys=OFF; UPDATE api_key SET current_version_id=999999 WHERE id=90; PRAGMA foreign_keys=ON;").unwrap();
    let before = phase1::source_fingerprints(&db);
    assert!(
        db.prepare_phase1_for_test(1_800_000_000_000, Phase1MigrationFailure::None, None)
            .unwrap_err()
            .contains("foreign key violations")
    );
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_nonempty_source_covers_preservation_and_reset_domains() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-source.sqlite").await;
    phase1::seed_source27(&db).await;
    phase1::assert_source27(&db);
    phase1::assert_seed_coverage(&db);
    phase1::export_source_fingerprints(&db);
    let before = phase1::source_fingerprints(&db);
    db.upgrade_to_facts_only27_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_conversion_stages_retained_versions_and_explains_all_discards() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-conversion.sqlite").await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    let before = phase1::source_fingerprints(&db);
    let report = db
        .prepare_phase1_prices_for_test(1_800_000_000_000)
        .unwrap();
    for (key, equal) in [("calendar_hashes", true), ("price_hashes", false)] {
        for hash in report[key].as_array().unwrap() {
            let columns = hash.as_str().unwrap().split(':').collect::<Vec<_>>();
            assert_eq!(columns.len(), 3);
            assert_eq!(
                columns[1] == columns[2],
                equal,
                "{key} version {}",
                columns[0]
            );
        }
    }
    phase1::export_conversion_report(&report);
    assert!(
        report["summary"]["retained_schedule_versions"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        report["summary"]["retained_price_versions"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(report["summary"]["discarded_v2_versions"].as_u64().unwrap() > 0);
    assert_eq!(report["summary"]["retained_schedule_versions"], json!(2));
    assert!(
        report["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "100:DISCARDED:0"),
        "V2-only root must disappear without a placeholder"
    );
    assert!(
        report["summary"]["discarded_special_versions"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        report["summary"]["retained_cards_without_effective_price"]
            .as_u64()
            .unwrap()
            > 0
    );
    for row in [
        "9801:RETAINED:~",
        "9802:DISCARDED:UNSUPPORTED_TIER_BASIS",
        "9803:RETAINED:~",
        "9804:RETAINED:~",
        "9901:RETAINED:~",
    ] {
        assert!(
            report["versions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == row),
            "{row}"
        );
    }
    assert!(
        report["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "9800:RETAINED:1")
    );
    assert!(
        report["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "9900:RETAINED:0")
    );
    let count = phase1::rows(
        &db,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM rate_card_version",
    )[0]
    .parse::<u64>()
    .unwrap();
    assert_eq!(report["versions"].as_array().unwrap().len() as u64, count);
    for value in report["versions"].as_array().unwrap() {
        let value = value.as_str().unwrap();
        assert!(
            value.contains(":RETAINED:~")
                || value.ends_with(":LEGACY_V2")
                || value.ends_with(":UNSUPPORTED_TIER_BASIS")
        );
    }
    assert_eq!(
        phase1::source_fingerprints(&db),
        before,
        "preparation cannot change source rows"
    );
    assert_eq!(
        db.prepare_phase1_prices_for_test(1_800_000_000_000)
            .unwrap(),
        report,
        "transaction-local staging must be removed after inspection"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_conversion_hash_failure_rolls_back_all_preparation() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-conversion-fault.sqlite").await;
    phase1::seed_source27(&db).await;
    db.execute_batch("UPDATE rate_card_version SET canonical_sha256=X'0000000000000000000000000000000000000000000000000000000000000000' WHERE id=(SELECT MIN(id) FROM rate_card_version WHERE pricing_schema_version=3)").await.unwrap();
    let before = phase1::source_fingerprints(&db);
    let error = db
        .prepare_phase1_prices_for_test(1_800_000_000_000)
        .unwrap_err();
    assert!(error.contains("V3 hash mismatch"), "{error}");
    assert_eq!(phase1::source_fingerprints(&db), before);
    phase1::assert_source27(&db);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_conversion_calendar_hash_failure_preserves_source_and_protection() {
    let db = TestDatabase::new_sqlite_source16_default("phase1-calendar-fault.sqlite").await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    let protection=phase1::rows(&db,"SELECT sql AS value FROM sqlite_master WHERE name='trg_pricing_schedule_version_immutable_update'")[0].clone();
    // Install malformed historical data in this isolated fixture, restoring
    // the exact original immutable trigger before exercising preparation.
    db.execute_batch(format!("BEGIN; DROP TRIGGER trg_pricing_schedule_version_immutable_update; UPDATE pricing_schedule_version SET canonical_sha256=X'0000000000000000000000000000000000000000000000000000000000000000' WHERE id=10001; {protection}; COMMIT;")).await.unwrap();
    let before = phase1::source_fingerprints(&db);
    let error = db
        .prepare_phase1_prices_for_test(1_800_000_000_000)
        .unwrap_err();
    assert!(error.contains("schedule hash mismatch"), "{error}");
    assert_eq!(phase1::source_fingerprints(&db), before);
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT sql AS value FROM sqlite_master WHERE name='trg_pricing_schedule_version_immutable_update'"
        ),
        [protection]
    );
    assert!(
        db.execute_batch("UPDATE pricing_schedule_version SET effective_from=2")
            .await
            .is_err()
    );
    phase1::assert_source27(&db);
    db.runtime().close_and_drain().await;
}

#[test]
fn postgres17_fixture_rejects_wrong_identity_before_connecting() {
    for url in [
        "postgres://postgres:synthetic@127.0.0.1:5432/cyder_database_refactor_phase1_test",
        "postgresql://postgres@localhost/cyder_database_refactor_phase1_test",
        "postgres://postgres@[::1]:15432/cyder_database_refactor_phase1_test",
    ] {
        assert!(TestDatabase::validate_phase1_postgres_url(url).is_ok());
    }
    for url in [
        "postgres://postgres@remote/cyder_database_refactor_phase1_test",
        "postgres://postgres@127.0.0.1/production",
        "postgres://app@127.0.0.1/cyder_database_refactor_phase1_test",
        "postgres://postgres@localhost.evil/cyder_database_refactor_phase1_test",
        "postgres://postgres@127.0.0.1:0/cyder_database_refactor_phase1_test",
        "postgres://postgres@127.0.0.1/cyder_database_refactor_phase1_test?host=remote",
        "host=localhost dbname=cyder_database_refactor_phase1_test user=postgres",
    ] {
        assert!(TestDatabase::validate_phase1_postgres_url(url).is_err());
    }
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_current_28_accepts_the_supported_earlier_prefix() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM __diesel_schema_migrations"
        ),
        ["16"]
    );
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    let target = phase1::source_fingerprints(&db);
    assert_eq!(target.len(), 73);
    assert_eq!(
        target
            .values()
            .map(|v| v["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    assert_eq!(
        phase1::rows(
            &db,
            "SELECT MAX(version) AS value FROM __diesel_schema_migrations"
        ),
        ["20261014120000"]
    );
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), target);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_current_28_real_startup_preserves_restart_and_registration_guards() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    phase1::seed_source27(&db).await;
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    let data = phase1::source_fingerprints(&db);
    let catalog = db.phase1_postgres_catalog_for_test().unwrap();
    assert_eq!(data.len(), 73);
    db.upgrade_to_phase1_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), data);
    assert_eq!(db.phase1_postgres_catalog_for_test().unwrap(), catalog);
    db.execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20261012090000'")
        .await
        .unwrap();
    assert!(
        db.upgrade_to_phase1_boundary_for_test()
            .unwrap_err()
            .contains("non-contiguous")
    );
    assert_eq!(phase1::source_fingerprints(&db), data);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_28_invalid_source_and_lossy_down_are_atomic() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    for (sql, reason) in [
        (
            "UPDATE rate_card_version SET canonical_sha256=decode(repeat('00',32),'hex') WHERE id=401",
            "V3 hash mismatch",
        ),
        (
            "UPDATE user_auth_session SET created_at=9223372036854775807,last_rotated_at=9223372036854775807,idle_expires_at=9223372036854775807,absolute_expires_at=9223372036854775807 WHERE id=9502",
            "overflows milliseconds",
        ),
    ] {
        TestDatabase::validate_phase1_postgres_url(&url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            "cyder_database_refactor_phase1_test",
            "postgres",
        );
        let db = TestDatabase::new_postgres_source16(&url).await;
        phase1::seed_source27(&db).await;
        db.execute_batch(sql).await.unwrap();
        let data = phase1::source_fingerprints(&db);
        let catalog = db.phase1_postgres_catalog_for_test().unwrap();
        let error = db
            .apply_phase1_postgres_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
            .unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert_eq!(phase1::source_fingerprints(&db), data);
        assert_eq!(db.phase1_postgres_catalog_for_test().unwrap(), catalog);
        phase1::assert_source27(&db);
        db.runtime().close_and_drain().await;
    }
    let db = TestDatabase::new_postgres_phase1_for_test(&url, 1_800_000_000_000).await;
    let data = phase1::source_fingerprints(&db);
    let catalog = db.phase1_postgres_catalog_for_test().unwrap();
    let mut conn = PgConnection::establish(&url).unwrap();
    let down = include_str!(
        "../migrations/postgres_r102/2026-10-14-120000_database_refactor_phase1/down.sql"
    );
    assert!(
        conn.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(down))
            .is_err()
    );
    assert_eq!(phase1::source_fingerprints(&db), data);
    assert_eq!(db.phase1_postgres_catalog_for_test().unwrap(), catalog);
    db.execute_batch("DROP INDEX uq_rate_card_effective_live")
        .await
        .unwrap();
    assert!(
        db.apply_phase1_postgres_for_test(1_800_000_000_001, Phase1MigrationFailure::None)
            .unwrap_err()
            .contains("catalog definition mismatch")
    );
    assert_eq!(phase1::source_fingerprints(&db), data);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_28_all_five_failures_restore_schema_and_source() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    for fault in [
        Phase1MigrationFailure::AfterPreparation,
        Phase1MigrationFailure::AfterHistoryClear,
        Phase1MigrationFailure::AfterConfigCopy,
        Phase1MigrationFailure::BeforeConstraintsRestore,
        Phase1MigrationFailure::BeforeRegistration,
    ] {
        TestDatabase::validate_phase1_postgres_url(&url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            "cyder_database_refactor_phase1_test",
            "postgres",
        );
        let db = TestDatabase::new_postgres_source16(&url).await;
        phase1::seed_source27(&db).await;
        phase1::seed_conversion_timeline(&db).await;
        let data = phase1::source_fingerprints(&db);
        let catalog = db.phase1_postgres_catalog_for_test().unwrap();
        let markers = phase1::rows(
            &db,
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
        );
        let error = db
            .apply_phase1_postgres_for_test(1_800_000_000_000, fault)
            .unwrap_err();
        assert!(error.contains("fault injection"), "{fault:?}: {error}");
        assert_eq!(phase1::source_fingerprints(&db), data, "{fault:?}");
        assert_eq!(
            db.phase1_postgres_catalog_for_test().unwrap(),
            catalog,
            "{fault:?}"
        );
        assert_eq!(
            phase1::rows(
                &db,
                "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version"
            ),
            markers
        );
        phase1::assert_source27(&db);
        db.execute_batch(
            "UPDATE user_key_policy SET max_keys_per_user=9,revision=revision+1 WHERE id=1",
        )
        .await
        .unwrap();
        assert!(
            db.execute_batch("UPDATE provider_version SET name='illegal history change'")
                .await
                .is_err()
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_28_upgrade_preserves_empty_provider_mask_segments() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    assert_empty_provider_mask_segments_survive_upgrade(db).await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_28_constraints_and_restart() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    db.apply_phase1_postgres_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
        .unwrap();
    assert_phase1_constraints_and_restart(db).await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_28_empty_and_nonempty_upgrade() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    let db = TestDatabase::new_postgres_phase1_for_test(&url, 1_800_000_000_000).await;
    let empty = phase1::source_fingerprints(&db);
    assert_eq!(empty.len(), 73);
    assert_eq!(
        empty
            .values()
            .map(|v| v["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    assert!(
        !db.apply_phase1_postgres_for_test(1_800_000_000_001, Phase1MigrationFailure::None)
            .unwrap()
    );
    assert_eq!(phase1::source_fingerprints(&db), empty);
    db.runtime().close_and_drain().await;
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    phase1::seed_source27(&db).await;
    phase1::seed_conversion_timeline(&db).await;
    let source = phase1::source_fingerprints(&db);
    let report = db
        .prepare_phase1_prices_for_test(1_800_000_000_000)
        .unwrap();
    assert!(
        report["summary"]["retained_price_versions"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        report["versions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row.as_str().unwrap().contains("DISCARD"))
    );
    phase1::export_conversion_report(&report);
    assert_eq!(
        phase1::source_fingerprints(&db),
        source,
        "conversion inspection must preserve all Source27 rows"
    );
    assert!(
        db.apply_phase1_postgres_for_test(1_800_000_000_000, Phase1MigrationFailure::None)
            .unwrap()
    );
    let target = phase1::source_fingerprints(&db);
    for table in [
        "operation_audit",
        "operation_audit_stage",
        "operations_event",
        "operations_event_stage",
        "operations_notification_settings",
        "operations_notification_gate",
        "operations_notification_admission",
        "operations_notification_outbox",
        "operations_notification_attempt",
        "credit_account",
        "credit_replenishment_plan_version",
        "fx_rate_source_state",
        "fx_rate_observation",
        "fx_rate_fact",
    ] {
        assert_eq!(source[table], target[table], "{table}");
    }
    let manifest: Value = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase1/target-manifest.json"
    ))
    .unwrap();
    for t in manifest["reset_tables"].as_array().unwrap() {
        assert_eq!(target[t.as_str().unwrap()]["rows"], 0);
    }
    assert!(
        !db.apply_phase1_postgres_for_test(1_800_000_000_001, Phase1MigrationFailure::None)
            .unwrap()
    );
    assert_eq!(phase1::source_fingerprints(&db), target);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 phase1 database"]
async fn postgres17_nonempty_source_is_pinned_to_27() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    phase1::seed_source27(&db).await;
    phase1::assert_source27(&db);
    phase1::assert_seed_coverage(&db);
    let before = phase1::source_fingerprints(&db);
    db.upgrade_to_facts_only27_boundary_for_test().unwrap();
    assert_eq!(phase1::source_fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}
