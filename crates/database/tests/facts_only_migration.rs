//! Bounded paired catalog/data preservation across the real 26 -> 27 startup.
#[path = "fixtures/operations_statistics/mod.rs"]
mod fixture;
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind, terminal_v20::TerminalStoreV20};
use fixture::baseline::accounting::snapshot::rows;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const INDEXES: &[&str] = &[
    "idx_credit_transaction_account_time",
    "idx_fx_fact_pair_time",
    "idx_fx_fact_effective_time",
];
fn digest<T: serde::Serialize>(v: &T) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(v).unwrap()))
}
fn catalog(db: &TestDatabase, names: &[String]) -> BTreeMap<String, Vec<String>> {
    let list = names
        .iter()
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(",");
    let retired_functions = ["marker", "money", "rebuild"]
        .iter()
        .flat_map(|family| {
            ["insert", "update", "delete"]
                .iter()
                .map(move |verb| format!("'trg_statistics_summary_{family}_{verb}_fn'"))
        })
        .collect::<Vec<_>>()
        .join(",");
    match db.backend() {
        DatabaseBackendKind::Sqlite => BTreeMap::from([
            (
                "retained_objects".into(),
                rows(
                    db,
                    &format!(
                        "SELECT type||':'||name||':'||tbl_name||':'||COALESCE(sql,'~') AS value FROM sqlite_master WHERE tbl_name IN ({list}) AND name NOT IN ('{}') ORDER BY type,name",
                        INDEXES.join("','")
                    ),
                ),
            ),
            (
                "retained_fks".into(),
                rows(
                    db,
                    &format!(
                        r#"SELECT m.name||':'||p.id||':'||p.seq||':'||p."table"||':'||p."from"||':'||COALESCE(p."to",'~')||':'||p.on_update||':'||p.on_delete AS value FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) p WHERE m.name IN ({list}) ORDER BY m.name,p.id,p.seq"#
                    ),
                ),
            ),
        ]),
        DatabaseBackendKind::Postgres => BTreeMap::from([
            (
                "retained_columns".into(),
                rows(
                    db,
                    &format!(
                        "SELECT table_name||':'||ordinal_position||':'||column_name||':'||data_type||':'||udt_name||':'||is_nullable||':'||COALESCE(column_default,'~') AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name IN ({list}) ORDER BY table_name,ordinal_position"
                    ),
                ),
            ),
            (
                "retained_constraints".into(),
                rows(
                    db,
                    &format!(
                        "SELECT c.relname||':'||n.conname||':'||pg_get_constraintdef(n.oid) AS value FROM pg_constraint n JOIN pg_class c ON c.oid=n.conrelid JOIN pg_namespace s ON s.oid=c.relnamespace WHERE s.nspname=current_schema() AND c.relname IN ({list}) ORDER BY c.relname,n.conname"
                    ),
                ),
            ),
            (
                "retained_indexes".into(),
                rows(
                    db,
                    &format!(
                        "SELECT tablename||':'||indexname||':'||indexdef AS value FROM pg_indexes WHERE schemaname=current_schema() AND tablename IN ({list}) AND indexname NOT IN ('{}') ORDER BY tablename,indexname",
                        INDEXES.join("','")
                    ),
                ),
            ),
            (
                "retained_functions".into(),
                rows(
                    db,
                    &format!(
                        "SELECT p.proname||':'||pg_get_function_identity_arguments(p.oid)||':'||pg_get_functiondef(p.oid) AS value FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=current_schema() AND p.prokind='f' AND p.proname NOT IN ({retired_functions}) ORDER BY p.proname,p.oid"
                    ),
                ),
            ),
            (
                "retained_triggers".into(),
                rows(
                    db,
                    &format!(
                        "SELECT c.relname||':'||t.tgname||':'||pg_get_triggerdef(t.oid) AS value FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace s ON s.oid=c.relnamespace WHERE s.nspname=current_schema() AND NOT t.tgisinternal AND c.relname IN ({list}) ORDER BY c.relname,t.tgname"
                    ),
                ),
            ),
        ]),
    }
}
async fn verify(db: &TestDatabase) {
    let (_, sources) = fixture::install_21(db).await;
    db.upgrade_to_summary_boundary_for_test().unwrap();
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2)").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let graph = fixture::transition::v19::mixed_input(db, mixed, scheduled, 4200).await;
    TerminalStoreV20::persist(db, fixture::native(graph, db))
        .await
        .unwrap();
    let all = fixture::login::source_graph(db);
    assert_eq!(all.len(), 114);
    let inventory: Value = serde_json::from_str(include_str!(
        "../../../task/evidence/database-facts-only/baseline/source-inventory.json"
    ))
    .unwrap();
    let original = inventory["schemas"]["sqlite"]["tables"]
        .as_object()
        .unwrap();
    let mut removed = inventory["references"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| {
            original.contains_key(*k)
                && !matches!(
                    k.as_str(),
                    "credit_balance_projection"
                        | "request_transform_segment_projection"
                        | "request_transform_issue_projection"
                )
        })
        .cloned()
        .collect::<Vec<_>>();
    removed.sort();
    assert_eq!(removed.len(), 29);
    let kept = all
        .iter()
        .filter(|(k, _)| !removed.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(kept.len(), 85);
    let names = kept.keys().cloned().collect::<Vec<_>>();
    let ddl = catalog(db, &names);
    let finance = fixture::baseline::accounting::snapshot::finance(db);
    let probe = db.restart_facts_only27_schema_for_test().unwrap();
    assert_eq!(probe.source_scan_queries, 0);
    assert_eq!(probe.control_reads, 0);
    assert_eq!(probe.shard_reads, 0);
    assert_eq!(probe.query_errors, 0);
    let after = fixture::login::source_graph(db);
    assert_eq!(
        after, kept,
        "every retained column and row must remain identical"
    );
    assert_eq!(
        catalog(db, &names),
        ddl,
        "retained PK/FK/CHECK/UNIQUE/default/trigger/index definitions must remain identical"
    );
    assert_eq!(
        fixture::baseline::accounting::snapshot::finance(db),
        finance
    );
    assert_eq!(after.values().map(|(cols, _)| cols.len()).max(), Some(28));
    let versions = rows(
        db,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 27);
    assert_eq!(versions.last().unwrap(), "20261012090000");
    let second = db.restart_facts_only27_schema_for_test().unwrap();
    assert_eq!(
        second.source_scan_queries
            + second.control_reads
            + second.shard_reads
            + second.query_errors,
        0
    );
    assert_eq!(fixture::login::source_graph(db), kept);
    let report = json!({"format":1,"backend":format!("{:?}",db.backend()),"migration_count":27,"before_tables":114,"after_tables":85,"max_columns":28,"approved_removed_tables":removed,"added_indexes":INDEXES,"retained_data":kept.iter().map(|(n,v)|(n.clone(),json!({"columns":v.0.len(),"rows":v.1.len(),"sha256_before":digest(v),"sha256_after":digest(&after[n])}))).collect::<BTreeMap<_,_>>(),"retained_catalog_sha256":digest(&ddl),"financial_sha256":digest(&finance),"startup_retired_source_reads":0,"restart_retired_source_reads":0});
    if let Ok(dir) = std::env::var("CYDER_FACTS_MIGRATION_EVIDENCE_DIR") {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(dir);
        assert!(
            path.to_string_lossy()
                .contains("database-facts-only/migration")
        );
        std::fs::create_dir_all(&path).unwrap();
        let name = if db.backend() == DatabaseBackendKind::Sqlite {
            "sqlite.json"
        } else {
            "postgres17.json"
        };
        std::fs::write(path.join(name), serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_26_to_27_preserves_all_retained_facts_and_objects() {
    let db = TestDatabase::new_sqlite_source16_default("facts-only-upgrade.sqlite").await;
    verify(&db).await;
}
#[tokio::test]
#[ignore = "requires named loopback PostgreSQL 17 database"]
async fn postgres17_26_to_27_preserves_all_retained_facts_and_objects() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_facts_migration_preservation_test",
        "postgres",
    );
    let db = TestDatabase::new_postgres_source16(&url).await;
    verify(&db).await;
}
