use cyder_database::{
    TestDatabase,
    terminal_v24::TerminalStoreV24,
    test_support::{provider_go_command as p32, v24_terminal},
};
use cyder_domain::cost::accounting::AccountingMode;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
enum Db {
    Sqlite(SqliteConnection),
    Postgres(PgConnection),
}
impl Db {
    fn execute(&mut self, sql: &str) -> diesel::QueryResult<()> {
        match self {
            Self::Sqlite(c) => c.batch_execute(sql),
            Self::Postgres(c) => c.batch_execute(sql),
        }
    }
    fn number(&mut self, sql: &str) -> i64 {
        let q = diesel::sql_query(sql);
        match self {
            Self::Sqlite(c) => q.get_result::<Number>(c),
            Self::Postgres(c) => q.get_result::<Number>(c),
        }
        .unwrap()
        .value
    }
    fn rows(&mut self, sql: &str) -> Vec<String> {
        let q = diesel::sql_query(sql);
        match self {
            Self::Sqlite(c) => q.load::<TextRow>(c),
            Self::Postgres(c) => q.load::<TextRow>(c),
        }
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
    }
    fn current(&mut self, fault: p32::FailurePoint) -> Result<(), String> {
        match self {
            Self::Sqlite(c) => p32::current_sqlite(c, fault),
            Self::Postgres(c) => p32::current_postgres(c, fault),
        }
    }
    fn catalog(&mut self) -> Value {
        match self { Self::Sqlite(_)=>serde_json::json!(self.rows("SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type,name")),Self::Postgres(c)=>p32::postgres_catalog(c) }
    }
    fn fingerprints(&mut self) -> BTreeMap<String, Vec<String>> {
        // This is the full native V24 set, including every tool/financial field.
        let manifest: BTreeMap<String, Vec<String>> = serde_json::from_str(include_str!(
            "../src/bootstrap/request_evidence_v24/target-manifest.json"
        ))
        .unwrap();
        assert_eq!(manifest.len(), 43);
        assert_eq!(manifest.values().map(Vec::len).sum::<usize>(), 401);
        self.fingerprints_for(manifest)
    }
    fn fingerprints_for(
        &mut self,
        manifest: BTreeMap<String, Vec<String>>,
    ) -> BTreeMap<String, Vec<String>> {
        manifest
            .into_iter()
            .map(|(t, columns)| {
                let fields = columns
                    .iter()
                    .map(|c| format!("\"{c}\""))
                    .collect::<Vec<_>>()
                    .join(",");
                let values = match self {
                    Self::Sqlite(_) => format!(
                        "json_array({})",
                        columns
                            .iter()
                            .map(|c| format!("quote(\"{c}\")"))
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                    Self::Postgres(_) => format!("json_build_array({fields})::text"),
                };
                let values = self.rows(&format!(
                    "SELECT {values} AS value FROM \"{t}\" ORDER BY {fields}"
                ));
                (t, values)
            })
            .collect()
    }
    fn registrations(&mut self) -> Vec<String> {
        self.rows("SELECT version || ':' || CAST(run_on AS TEXT) AS value FROM __diesel_schema_migrations ORDER BY version")
    }
    fn clean(&mut self) {
        let n = match self {
            Self::Sqlite(_) => self.number("SELECT count(*) AS value FROM sqlite_temp_master"),
            Self::Postgres(_) => self.number(
                "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()",
            ),
        };
        assert_eq!(n, 0);
        if let Self::Sqlite(_) = self {
            assert_eq!(
                self.number("SELECT foreign_keys AS value FROM pragma_foreign_keys"),
                1
            );
            assert_eq!(
                self.number("SELECT legacy_alter_table AS value FROM pragma_legacy_alter_table"),
                0
            );
            assert_eq!(
                self.number("SELECT temp_store AS value FROM pragma_temp_store"),
                2
            );
            assert_eq!(
                self.number("SELECT count(*) AS value FROM pragma_foreign_key_check"),
                0
            );
        }
    }
    fn provider_insert(&mut self, id: i64, channel: &str, version: i32) -> diesel::QueryResult<()> {
        let result=self.execute(&format!("BEGIN; INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES({id},{},'provider-{id}','Provider {id}',0,1,1); INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES({},{id},TRUE,'QUEUE',1,'{channel}',{version},'{{}}'); COMMIT;",id+1,id+1));
        if result.is_err() {
            self.execute("ROLLBACK").unwrap();
        }
        result
    }
}
fn connect_sqlite(db: &TestDatabase) -> Db {
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
    )
    .unwrap();
    Db::Sqlite(c)
}
async fn seed(db: &TestDatabase) {
    v24_terminal::seed(db, AccountingMode::WalletAndCost, true).await;
    v24_terminal::seed_tool(db).await;
    TerminalStoreV24::persist(db, v24_terminal::input_with_tool(9001))
        .await
        .unwrap();
    let bytes = if db.database_url().starts_with("postgres") {
        "decode('010203','hex')"
    } else {
        "X'010203'"
    };
    db.execute_transactional_fixture_batch(format!("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(60,62,'second','Second',1,1,2);
INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(61,60,TRUE,'QUEUE',1,'OPENAI',1,'{{}}'),(62,60,TRUE,'RANDOM',2,'DEEPSEEK',2,'{{}}');
INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(70,71,'preserved',0,1,1);
INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(71,70,'preserved',10,TRUE,'FOLLOW_TARGET',1);
INSERT INTO request_patch_variant(id,provider_id,request_contract,model_id,current_version_id,revision,created_at,updated_at) VALUES(80,1,'OPENAI_CHAT_COMPLETIONS',10,81,0,1,1);
INSERT INTO request_patch_variant_version(id,variant_id,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at) VALUES(81,80,TRUE,FALSE,1,'[]',{bytes},1);
INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES(91,7,'preserved-refresh',2,'preserved-signing-key','00000000-0000-4000-8000-000000000001',1,2,1800000001000,1800000002000);
INSERT INTO credit_replenishment_plan(user_id,current_version_id,revision,enabled,next_scheduled_at,created_at,updated_at) VALUES(7,90,1,TRUE,1800000001000,1,1);
INSERT INTO credit_replenishment_plan_version VALUES(90,7,'FIXED_GRANT',123,NULL,'DAILY','Asia/Shanghai',1);
INSERT INTO request_artifact(request_record_id,artifact_kind,storage_backend,object_state,object_state_updated_at,captured_at,content_type,content_encoding,original_size_bytes,stored_size_bytes,content_sha256,object_sha256) VALUES(9001,'UPSTREAM_RESPONSE','LOCAL','PRESENT',100,100,'JSON','IDENTITY',3,3,'{}','{}');", "a".repeat(64),"b".repeat(64))).await.unwrap();
}
fn fresh(c: &mut Db) {
    let empty_catalog = c.catalog();
    for fault in [
        p32::FailurePoint::AfterCopy,
        p32::FailurePoint::AfterReplaceConstraints,
        p32::FailurePoint::BeforeRegistration,
        p32::FailurePoint::AfterRegistrationBeforeCommit,
    ] {
        let error = c.current(fault).unwrap_err();
        assert!(error.contains("InjectedFailure"), "{fault:?}: {error}");
        assert_eq!(c.catalog(), empty_catalog, "fresh outer chain: {fault:?}");
        c.clean();
    }
    c.current(p32::FailurePoint::None).unwrap();
    let registrations = c.registrations();
    assert_eq!(registrations.len(), 32);
    assert!(registrations[31].starts_with(p32::VERSION));
    assert!(registrations.windows(2).all(|w| w[0] < w[1]));
    let values = c.fingerprints();
    let catalog = c.catalog();
    c.current(p32::FailurePoint::None).unwrap();
    assert_eq!(c.fingerprints(), values);
    assert_eq!(c.catalog(), catalog);
    assert_eq!(c.registrations(), registrations);
    c.clean();
}
fn upgrade(c: &mut Db) {
    assert_eq!(c.registrations().len(), 31);
    assert_eq!(
        c.number("SELECT count(*) AS value FROM request_record_tool"),
        1
    );
    let before = c.fingerprints();
    let source = c.catalog();
    let registration = c.registrations();
    let provider_oid = match c {
        Db::Postgres(_) => {
            Some(c.number("SELECT 'provider_version'::regclass::oid::bigint AS value"))
        }
        _ => None,
    };
    for fault in [
        p32::FailurePoint::AfterCopy,
        p32::FailurePoint::AfterReplaceConstraints,
        p32::FailurePoint::BeforeRegistration,
        p32::FailurePoint::AfterRegistrationBeforeCommit,
    ] {
        let error = c.current(fault).unwrap_err();
        assert!(error.contains("InjectedFailure"), "{fault:?}: {error}");
        assert_eq!(c.fingerprints(), before, "{fault:?}");
        assert_eq!(c.catalog(), source, "{fault:?}");
        assert_eq!(c.registrations(), registration, "{fault:?}");
        c.clean();
    }
    c.current(p32::FailurePoint::None).unwrap();
    assert_eq!(c.fingerprints(), before);
    c.clean();
    if let Some(oid) = provider_oid {
        assert_eq!(
            c.number("SELECT 'provider_version'::regclass::oid::bigint AS value"),
            oid
        );
    }
    assert_eq!(c.registrations().len(), 32);
    c.provider_insert(1000, "OPENCODE_GO", 2).unwrap();
    c.provider_insert(1100, "COMMAND_CODE", 2).unwrap();
    for (id, channel, version) in [
        (1200, "OPENCODE_GO", 1),
        (1300, "COMMAND_CODE", 1),
        (1400, "UNKNOWN", 2),
    ] {
        assert!(c.provider_insert(id, channel, version).is_err());
    }
    for sql in [
        "UPDATE provider_version SET config_json='{}' WHERE id=2",
        "DELETE FROM provider_version WHERE id=2",
        "INSERT INTO provider_version SELECT * FROM provider_version WHERE id=2",
        "INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(9999,9999,TRUE,'QUEUE',1,'OPENCODE_GO',2,'{}')",
    ] {
        assert!(c.execute(sql).is_err());
    }
    let values = c.fingerprints();
    let catalog = c.catalog();
    c.current(p32::FailurePoint::None).unwrap();
    assert_eq!(c.fingerprints(), values);
    assert_eq!(c.catalog(), catalog);
    c.clean();
}
#[tokio::test]
async fn sqlite_m01_fresh_current32_exact_and_idempotent() {
    let mut c = SqliteConnection::establish(":memory:").unwrap();
    c.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
    )
    .unwrap();
    fresh(&mut Db::Sqlite(c));
}
#[tokio::test]
async fn sqlite_m02_m06_native31_full_preservation_constraints_and_rollback() {
    let db = p32::source31_sqlite("provider32-native.db").await;
    seed(&db).await;
    db.runtime().close_and_drain().await;
    upgrade(&mut connect_sqlite(&db));
}
#[tokio::test]
async fn sqlite_m07_corrupt_target_is_rejected_without_repair() {
    for sql in [
        "DROP TRIGGER trg_immutable_provider_version_update",
        "PRAGMA writable_schema=ON; UPDATE sqlite_master SET sql=replace(sql,'OPENCODE_GO','CHANGED_GO') WHERE name='provider_version'; PRAGMA writable_schema=OFF; PRAGMA schema_version=999",
        "INSERT INTO __diesel_schema_migrations(version) VALUES('99999999999999')",
        "UPDATE __diesel_schema_migrations SET version='20261102120001' WHERE version='20261102120000'",
    ] {
        let db = TestDatabase::new_sqlite_default("provider32-corrupt.db").await;
        db.runtime().close_and_drain().await;
        let mut c = connect_sqlite(&db);
        c.execute(sql).unwrap();
        let before = c.catalog();
        let registration = c.registrations();
        assert!(c.current(p32::FailurePoint::None).is_err());
        assert_eq!(c.catalog(), before);
        assert_eq!(c.registrations(), registration);
        c.clean();
    }
}
#[test]
fn m08_postgres_url_guard_rejects_wrong_database_host_user_and_options() {
    for url in [
        "postgres://postgres:x@localhost:55432/other",
        "postgres://postgres:x@remote:55432/cyder_provider_go_command_test",
        "postgres://user:x@localhost:55432/cyder_provider_go_command_test",
        "postgres://postgres:x@localhost:55432/cyder_provider_go_command_test?options=-csearch_path=other",
        "postgres://postgres:x@localhost.evil:55432/cyder_provider_go_command_test",
    ] {
        assert!(p32::validate_postgres_url(url).is_err());
    }
    for host in ["127.0.0.1", "localhost", "[::1]"] {
        p32::validate_postgres_url(&format!(
            "postgres://postgres:x@{host}:55432/cyder_provider_go_command_test"
        ))
        .unwrap();
    }
}
fn pg_url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PG17 URL required");
    p32::validate_postgres_url(&url).unwrap();
    url
}
#[test]
#[ignore = "requires dedicated isolated PostgreSQL17"]
fn postgres17_m01_fresh_current32_exact_and_idempotent() {
    let mut c = Db::Postgres(p32::reset_postgres(&pg_url()));
    fresh(&mut c);
}
#[tokio::test]
#[ignore = "requires dedicated isolated PostgreSQL17"]
async fn postgres17_m02_m06_native31_full_preservation_constraints_and_rollback() {
    let url = pg_url();
    let db = p32::source31_postgres(&url).await;
    seed(&db).await;
    db.runtime().close_and_drain().await;
    upgrade(&mut Db::Postgres(PgConnection::establish(&url).unwrap()));
}
#[test]
#[ignore = "requires dedicated isolated PostgreSQL17"]
fn postgres17_m07_corrupt_target_is_rejected_without_repair() {
    let url = pg_url();
    for sql in [
        "DROP TRIGGER trg_immutable_provider_version ON provider_version",
        "ALTER TABLE provider_version DROP CONSTRAINT provider_version_channel_type_check; ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check CHECK(channel_type IN ('OPENAI'))",
        "INSERT INTO __diesel_schema_migrations(version) VALUES('99999999999999')",
        "UPDATE __diesel_schema_migrations SET version='20261102120001' WHERE version='20261102120000'",
    ] {
        let mut c = Db::Postgres(p32::reset_postgres(&url));
        c.current(p32::FailurePoint::None).unwrap();
        c.execute(sql).unwrap();
        let catalog = c.catalog();
        let registration = c.registrations();
        assert!(c.current(p32::FailurePoint::None).is_err());
        assert_eq!(c.catalog(), catalog);
        assert_eq!(c.registrations(), registration);
        c.clean();
    }
}

#[test]
fn m08_postgres_identity_guard_rejects_before_any_reset() {
    p32::validate_postgres_identity(p32::POSTGRES_DATABASE, "postgres", "170010").unwrap();
    for (database, user, version) in [
        ("production", "postgres", "170010"),
        (p32::POSTGRES_DATABASE, "other", "170010"),
        (p32::POSTGRES_DATABASE, "postgres", "160010"),
        (p32::POSTGRES_DATABASE, "postgres", "180001"),
        (p32::POSTGRES_DATABASE, "postgres", "invalid"),
    ] {
        assert!(p32::validate_postgres_identity(database, user, version).is_err());
    }
}

async fn seed30(db: &TestDatabase) {
    use cyder_database::{terminal_v23::TerminalStoreV23, test_support::phase3_terminal};
    phase3_terminal::seed(db, AccountingMode::WalletAndCost, true).await;
    phase3_terminal::seed_tool(db).await;
    TerminalStoreV23::persist(db, phase3_terminal::input_with_tool(9001))
        .await
        .unwrap();
}
fn reject_source30(c: &mut Db) {
    let manifest = serde_json::from_str(include_str!(
        "../src/bootstrap/database_refactor_phase3/target-manifest.json"
    ))
    .unwrap();
    let before = c.fingerprints_for(manifest);
    let schema = c.catalog();
    let registration = c.registrations();
    let error = c.current(p32::FailurePoint::None).unwrap_err();
    assert!(
        error.contains("requires empty Source30 request_record_tool"),
        "{error}"
    );
    let manifest = serde_json::from_str(include_str!(
        "../src/bootstrap/database_refactor_phase3/target-manifest.json"
    ))
    .unwrap();
    assert_eq!(c.fingerprints_for(manifest), before);
    assert_eq!(c.catalog(), schema);
    assert_eq!(c.registrations(), registration);
    c.clean();
}
fn prepare_prefix(c: &mut Db, steps: usize) {
    use cyder_database::test_support::{
        phase2_preparation as p2, phase3_preparation as p3, v24_migration as v24,
    };
    if steps == 0 {
        return;
    }
    match c {
        Db::Sqlite(c) => {
            p2::historical_sqlite(c, steps.min(29)).unwrap();
            if steps == 30 {
                p3::current_sqlite(c, p32::AT, p3::FailurePoint::None).unwrap();
            }
            if steps == 31 {
                v24::current_sqlite(c, p32::AT, v24::FailurePoint::None).unwrap();
            }
        }
        Db::Postgres(c) => {
            p2::historical_postgres(c, steps.min(29)).unwrap();
            if steps == 30 {
                p3::current_postgres(c, p32::AT, p3::FailurePoint::None).unwrap();
            }
            if steps == 31 {
                v24::current_postgres(c, p32::AT, v24::FailurePoint::None).unwrap();
            }
        }
    }
    assert_eq!(c.registrations().len(), steps);
}
fn product_startup(url: &str, c: &mut Db) {
    use cyder_database::startup::StartupDatabaseConnection;
    use std::time::Duration;
    drop(StartupDatabaseConnection::establish(url, Duration::from_secs(5)).unwrap());
    assert_eq!(c.registrations().len(), 32);
    let before = c.fingerprints();
    let catalog = c.catalog();
    let registrations = c.registrations();
    drop(StartupDatabaseConnection::establish(url, Duration::from_secs(5)).unwrap());
    assert_eq!(c.fingerprints(), before);
    assert_eq!(c.catalog(), catalog);
    assert_eq!(c.registrations(), registrations);
}
#[test]
fn sqlite_product_startup_empty_and_every_supported_prefix_reaches32_and_restarts() {
    for steps in std::iter::once(0).chain(16..=31) {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("prefix.db").to_str().unwrap().to_owned();
        let mut c = Db::Sqlite(SqliteConnection::establish(&url).unwrap());
        prepare_prefix(&mut c, steps);
        product_startup(&url, &mut c);
    }
}
#[test]
#[ignore = "requires dedicated isolated PostgreSQL17"]
fn postgres17_product_startup_empty_and_every_supported_prefix_reaches32_and_restarts() {
    let url = pg_url();
    for steps in std::iter::once(0).chain(16..=31) {
        let mut c = Db::Postgres(p32::reset_postgres(&url));
        prepare_prefix(&mut c, steps);
        product_startup(&url, &mut c);
    }
}
#[tokio::test]
async fn sqlite_m03_source30_native_v23_tools_still_rejected_and_preserved() {
    let db = cyder_database::test_support::source30::empty_sqlite("provider32-source30.db").await;
    seed30(&db).await;
    db.runtime().close_and_drain().await;
    reject_source30(&mut connect_sqlite(&db));
}
#[tokio::test]
#[ignore = "requires dedicated isolated PostgreSQL17"]
async fn postgres17_m03_source30_native_v23_tools_still_rejected_and_preserved() {
    let url = pg_url();
    let db = p32::source30_postgres(&url).await;
    seed30(&db).await;
    db.runtime().close_and_drain().await;
    reject_source30(&mut Db::Postgres(PgConnection::establish(&url).unwrap()));
}
