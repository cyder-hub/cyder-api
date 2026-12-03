use std::{
    collections::BTreeSet,
    sync::{Arc, Barrier, Mutex},
};

use cyder_database::test_support::{
    BootstrapFailure,
    fresh::{self, Database},
};
use diesel::{Connection as _, PgConnection, SqliteConnection};
use diesel_migrations::MigrationHarness;

// PostgreSQL tests own an initially empty, explicitly labelled test database.
// Cleanup is enabled only after independent resource and empty-namespace checks.
pub(super) struct Fixture {
    pub(super) db: Database,
    url: String,
    _directory: Option<tempfile::TempDir>,
    owns_postgres: bool,
}

impl Fixture {
    pub(super) fn new(postgres: bool) -> Self {
        if !postgres {
            let (directory, connection) = fresh::open_sqlite_file();
            return Self {
                url: directory
                    .path()
                    .join("test.sqlite")
                    .to_str()
                    .unwrap()
                    .into(),
                db: Database::Sqlite(connection),
                _directory: Some(directory),
                owns_postgres: false,
            };
        }
        let url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("owned PostgreSQL test resource required");
        assert!(fresh::isolated_postgres_url(&url));
        let mut db = Database::Postgres(PgConnection::establish(&url).unwrap());
        assert_eq!(
            db.text("SELECT current_database() || ':' || current_user AS value"),
            url.rsplit('/').next().unwrap().to_owned() + ":cyder_rebase_test"
        );
        assert_eq!(db.text("SELECT COALESCE(shobj_description(oid,'pg_database'),'') AS value FROM pg_database WHERE datname=current_database()"), "cyder task 1.0-rebase test resource");
        assert_eq!(db.text("SELECT ((SELECT count(*) FROM pg_class WHERE relnamespace='public'::regnamespace) + (SELECT count(*) FROM pg_proc WHERE pronamespace='public'::regnamespace) + (SELECT count(*) FROM pg_type WHERE typnamespace='public'::regnamespace))::text AS value"), "0",
            "never reset or claim a nonempty test target");
        Self {
            db,
            url,
            _directory: None,
            owns_postgres: true,
        }
    }

    pub(super) fn initialize(&mut self, fault: BootstrapFailure) -> Result<bool, String> {
        match &mut self.db {
            Database::Sqlite(conn) => fresh::initialize_sqlite(conn, fault),
            Database::Postgres(conn) => fresh::initialize_postgres(conn, fault),
        }
    }
    fn initialize_with_clock(
        &mut self,
        fault: BootstrapFailure,
        now: impl Fn() -> i64,
    ) -> Result<bool, String> {
        match &mut self.db {
            Database::Sqlite(conn) => fresh::initialize_sqlite_with_clock(conn, fault, now),
            Database::Postgres(conn) => fresh::initialize_postgres_with_clock(conn, fault, now),
        }
    }

    pub(super) async fn runtime(&mut self) -> Arc<cyder_database::runtime::DatabaseRuntime> {
        self.startup();
        self.connect_runtime().await
    }

    pub(super) async fn connect_runtime(&self) -> Arc<cyder_database::runtime::DatabaseRuntime> {
        Arc::new(
            cyder_database::runtime::DatabaseRuntime::connect(
                &self.url,
                5,
                cyder_database::DatabaseIoConfig::default(),
                Arc::new(cyder_domain::id::IdGenerator::new(0)),
            )
            .await
            .unwrap(),
        )
    }

    pub(super) fn startup(&self) -> cyder_database::startup::StartupDatabaseConnection {
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
            &self.url,
            std::time::Duration::from_secs(10),
        )
        .unwrap()
    }

    pub(super) async fn repository(&mut self) -> cyder_database::TestDatabase {
        if self.db.is_postgres() {
            cyder_database::TestDatabase::from_existing_postgres(&self.url).await
        } else {
            cyder_database::TestDatabase::from_existing_sqlite(
                self._directory.take().unwrap(),
                self.url.clone(),
                5,
                cyder_database::DatabaseIoConfig::default(),
            )
            .await
        }
    }

    fn marker(&mut self) {
        let versions = match &mut self.db {
            Database::Sqlite(conn) => conn.applied_migrations(),
            Database::Postgres(conn) => conn.applied_migrations(),
        }
        .unwrap();
        assert!(versions.is_empty());
    }

    fn object_count(&mut self) -> String {
        self.db.text(if self.db.is_postgres() {
            "SELECT count(*)::text AS value FROM pg_class WHERE relnamespace='public'::regnamespace AND relkind='r'"
        } else {
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_schema WHERE type='table'"
        })
    }

    fn snapshot(&mut self) -> String {
        self.db.text(if self.db.is_postgres() {
            include_str!("schema/postgres-catalog.sql")
        } else {
            // Include the technical table in the rejection fingerprint.
            "SELECT json_group_array(json_object('type',type,'name',name,'table',tbl_name,'sql',sql)) AS value FROM (SELECT * FROM sqlite_schema ORDER BY type,name)"
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.owns_postgres {
            let result = self
                .db
                .try_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public");
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[test]
        fn $sqlite() {
            $body(false);
        }
        #[test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        fn $postgres() {
            $body(true);
        }
    };
}

type Trace = Arc<Mutex<Vec<String>>>;
fn trace(db: &mut Database) -> Trace {
    use diesel::connection::InstrumentationEvent;
    let trace = Trace::default();
    let captured = trace.clone();
    let record = move |event: InstrumentationEvent<'_>| {
        if let InstrumentationEvent::StartQuery { query, .. } = event {
            captured.lock().unwrap().push(query.to_string());
        }
    };
    match db {
        Database::Sqlite(conn) => conn.set_instrumentation(record),
        Database::Postgres(conn) => conn.set_instrumentation(record),
    }
    trace
}

both!(
    sqlite_initialization_and_restart,
    postgres_initialization_and_restart,
    initialization_and_restart
);
fn initialization_and_restart(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let before_start = chrono::Utc::now().timestamp_millis();
    assert_eq!(fixture.initialize(BootstrapFailure::None).unwrap(), true);
    let after_start = chrono::Utc::now().timestamp_millis();
    assert_eq!(fixture.object_count(), "44");
    assert_eq!(
        fixture
            .db
            .text("SELECT max(version) AS value FROM __diesel_schema_migrations"),
        "20261203000000"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"),
        "2"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(DISTINCT updated_at) AS TEXT) AS value FROM system_setting"),
        "1"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(sum(revision) AS TEXT) AS value FROM system_setting"),
        "0"
    );
    for (key, value) in [
        ("user.max_keys_per_user", "5"),
        ("user.default_group_id", "null"),
        ("fx.automatic_enabled", "true"),
    ] {
        assert_eq!(
            fixture.db.text(&format!(
                "SELECT value_json AS value FROM system_setting WHERE setting_key='{key}'"
            )),
            value
        );
    }
    let catalog: serde_json::Value =
        serde_json::from_str(include_str!("schema/postgres-catalog.json")).unwrap();
    let tables: BTreeSet<_> = catalog["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|column| column["table"].as_str().unwrap())
        .collect();
    assert_eq!(tables.len(), 43);
    for table in tables
        .into_iter()
        .filter(|table| !matches!(*table, "system_setting" | "fx_rate_fact"))
    {
        assert_eq!(
            fixture.db.text(&format!(
                "SELECT CAST(count(*) AS TEXT) AS value FROM {table}"
            )),
            "0"
        );
    }
    let initial = preset_fact(&mut fixture, before_start..=after_start);
    fixture.db.execute("UPDATE system_setting SET value_json='7',revision=1,updated_at=updated_at+1 WHERE setting_key='user.max_keys_per_user'");
    let saved = fixture.db.text("SELECT CAST(updated_at AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'");
    fixture
        .db
        .execute("CREATE INDEX operator_setting_revision ON system_setting(revision)");
    let trace = trace(&mut fixture.db);
    assert!(!fixture.initialize(BootstrapFailure::None).unwrap());
    let queries = trace.lock().unwrap().join("\n").to_ascii_lowercase();
    assert!(!queries.contains("foreign_key_check") && !queries.contains("integrity_check"));
    assert!(!queries.contains("access exclusive") && !queries.contains("validate constraint"));
    assert!(!queries.contains("insert into") && !queries.contains("update system_setting"));
    assert!(!queries.contains("from request_record") && !queries.contains("from users"));
    assert_eq!(
        preset_fact(&mut fixture, before_start..=after_start),
        initial
    );
    if postgres {
        assert!(queries.contains("pg_advisory_xact_lock(731702201,0)"));
    } else {
        assert!(queries.contains("begin immediate"));
    }
    assert_eq!(fixture.db.text("SELECT value_json AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'"), "7");
    assert_eq!(fixture.db.text("SELECT CAST(updated_at AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'"), saved);
    fixture
        .db
        .execute("DELETE FROM system_setting WHERE setting_key='user.default_group_id'");
    assert!(fixture.initialize(BootstrapFailure::None).is_err());
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM system_setting"),
        "2"
    );
}

both!(
    sqlite_unregistered_database_requires_an_empty_namespace,
    postgres_unregistered_database_requires_an_empty_namespace,
    empty_marker
);
fn empty_marker(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    fixture.marker();
    assert_rejected_without_writes(&mut fixture);
}

both!(
    sqlite_faults_roll_back_base_settings_and_registration,
    postgres_faults_roll_back_base_settings_and_registration,
    faults
);
fn faults(postgres: bool) {
    for fault in [
        BootstrapFailure::AfterMigration,
        BootstrapFailure::AfterSettings,
        BootstrapFailure::AfterDiagnosticAccountingSchema,
        BootstrapFailure::AfterPresetFx,
        BootstrapFailure::BeforeCommit,
        BootstrapFailure::DeferredCommit,
    ] {
        let mut fixture = Fixture::new(postgres);
        let before = fixture.snapshot();
        assert!(fixture.initialize(fault).is_err(), "{fault:?}");
        assert_eq!(fixture.snapshot(), before);
        assert_eq!(fixture.object_count(), "0");
        assert!(fixture.initialize(BootstrapFailure::None).unwrap());
    }
}

both!(
    sqlite_rejects_unknown_objects_and_registration_without_writes,
    postgres_rejects_unknown_objects_and_registration_without_writes,
    rejection
);
fn rejection(postgres: bool) {
    for setup in [
        "CREATE TABLE unregistered(id INTEGER)",
        "CREATE VIEW __diesel_schema_migrations AS SELECT '20261106000000' AS version",
    ] {
        let mut fixture = Fixture::new(postgres);
        fixture.db.execute(setup);
        assert_rejected_without_writes(&mut fixture);
    }
    for versions in [
        "('20260916090000')",
        "('unknown')",
        "('20261106000000'),('20261106000001')",
        "('20261203000000')",
        "('20261106000000')",
    ] {
        let mut fixture = Fixture::new(postgres);
        fixture.marker();
        fixture.db.execute(&format!(
            "INSERT INTO __diesel_schema_migrations(version) VALUES {versions}"
        ));
        assert_rejected_without_writes(&mut fixture);
    }
    let mut fixture = Fixture::new(postgres);
    fixture.db.install_registered_base();
    for staged_version in ["20261202000001", "20261202000002", "20261202000003"] {
        fixture.db.execute(&format!(
            "INSERT INTO __diesel_schema_migrations(version) VALUES ('{staged_version}')"
        ));
        assert!(
            assert_rejected_without_writes(&mut fixture)
                .contains("migration history is not a prefix")
        );
        fixture.db.execute(&format!(
            "DELETE FROM __diesel_schema_migrations WHERE version='{staged_version}'"
        ));
    }
    drop(fixture);
    let mut fixture = Fixture::new(postgres);
    fixture.marker();
    fixture.db.execute("CREATE TABLE unregistered(id INTEGER)");
    assert_rejected_without_writes(&mut fixture);
}

fn assert_rejected_without_writes(fixture: &mut Fixture) -> String {
    let before = fixture.snapshot();
    let trace = trace(&mut fixture.db);
    let error = fixture.initialize(BootstrapFailure::None).unwrap_err();
    for query in trace.lock().unwrap().iter() {
        let upper = query.trim_start().to_ascii_uppercase();
        assert!(
            upper.starts_with("SELECT")
                || upper.starts_with("PRAGMA BUSY_TIMEOUT=")
                || upper.starts_with(
                    "SET LOCAL LOCK_TIMEOUT='10S'; SELECT PG_ADVISORY_XACT_LOCK(731702201,0)"
                )
                || upper.starts_with("BEGIN")
                || upper == "ROLLBACK",
            "rejection performed a non-read-only operation: {query}"
        );
    }
    assert_eq!(fixture.snapshot(), before);
    error
}

both!(
    sqlite_concurrent_initialization_commits_one_base,
    postgres_concurrent_initialization_commits_one_base,
    concurrent
);
fn concurrent(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let url = fixture.url.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                if postgres {
                    let mut conn = PgConnection::establish(&url).unwrap();
                    barrier.wait();
                    fresh::initialize_postgres(&mut conn, BootstrapFailure::None)
                } else {
                    let mut conn = SqliteConnection::establish(&url).unwrap();
                    barrier.wait();
                    fresh::initialize_sqlite(&mut conn, BootstrapFailure::None)
                }
            })
        })
        .collect();
    let initialized = handles
        .into_iter()
        .map(|handle| handle.join().unwrap().unwrap())
        .filter(|created| *created)
        .count();
    assert_eq!(initialized, 1);
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM system_setting"),
        "3"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"),
        "2"
    );
    preset_fact(&mut fixture, 0..=i64::MAX);
}

fn preset_fact(fixture: &mut Fixture, adoption: std::ops::RangeInclusive<i64>) -> String {
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM fx_rate_fact"),
        "1"
    );
    let value = fixture.db.text("SELECT CAST(id AS TEXT) || ':' || CAST(effective_at AS TEXT) AS value FROM fx_rate_fact WHERE quote_currency='CNY' AND rate_numerator=72691 AND rate_denominator=10907 AND source='PRESET' AND provider_date IS NULL AND manual_reason IS NULL");
    let (id, at) = value.split_once(':').unwrap();
    assert!(id.parse::<i64>().unwrap() > 0);
    assert!(adoption.contains(&at.parse::<i64>().unwrap()), "{value}");
    value
}

both!(
    sqlite_preset_fx_upgrades_only_empty_tables_atomically,
    postgres_preset_fx_upgrades_only_empty_tables_atomically,
    preset_fx_upgrade
);
fn preset_fx_upgrade(postgres: bool) {
    const AT: i64 = 1796100000000;
    {
        let mut fixture = Fixture::new(postgres);
        fixture.db.install_registered_base();
        let base_catalog = fixture.snapshot();
        let base_rows = fixture.db.snapshot();
        for fault in [
            BootstrapFailure::AfterPresetFx,
            BootstrapFailure::BeforeCommit,
            BootstrapFailure::DeferredCommit,
        ] {
            assert!(
                fixture.initialize_with_clock(fault, || AT).is_err(),
                "{fault:?}"
            );
            assert_eq!(fixture.snapshot(), base_catalog, "{fault:?}");
            assert_eq!(fixture.db.snapshot(), base_rows, "{fault:?}");
        }
        assert!(
            fixture
                .initialize_with_clock(BootstrapFailure::None, || AT)
                .unwrap()
        );
        let adopted = preset_fact(&mut fixture, AT..=AT);
        let mut upgraded = fixture.db.snapshot();
        assert_eq!(upgraded["fx_rate_fact"].1.len(), 1);
        upgraded.get_mut("fx_rate_fact").unwrap().1.clear();
        assert_eq!(upgraded, without_retired_setting(base_rows));
        assert!(
            !fixture
                .initialize_with_clock(BootstrapFailure::None, || panic!(
                    "restart sampled the clock"
                ))
                .unwrap()
        );
        assert_eq!(preset_fact(&mut fixture, AT..=AT), adopted);
        fixture.db.execute("BEGIN");
        fixture.db.rejects(
            "INSERT INTO fx_rate_fact VALUES(99,'CNY',72691,10907,'PRESET','2026-12-01',NULL,1)",
        );
        fixture.db.rejects(
            "INSERT INTO fx_rate_fact VALUES(99,'CNY',72691,10907,'PRESET',NULL,'reason',1)",
        );
        fixture
            .db
            .rejects("INSERT INTO fx_rate_fact VALUES(99,'CNY',7,1,'ECB',NULL,NULL,1)");
        fixture
            .db
            .rejects("INSERT INTO fx_rate_fact VALUES(99,'CNY',7,1,'MANUAL','2026-12-01',NULL,1)");
        fixture
            .db
            .rejects("UPDATE fx_rate_fact SET rate_numerator=7");
        fixture.db.rejects("DELETE FROM fx_rate_fact");
        fixture.db.check_foreign_keys();
        fixture.db.execute("ROLLBACK");
    }
    for future_only in [true, false] {
        let mut fixture = Fixture::new(postgres);
        fixture.db.install_registered_base();
        if future_only {
            fixture.db.execute("INSERT INTO fx_rate_fact VALUES(502,'CNY',15,2,'ECB','2026-12-01',NULL,4102444800000)");
        } else {
            fixture.db.seed_legacy_diagnostics();
        }
        let before = fixture.db.snapshot();
        assert!(
            fixture
                .initialize_with_clock(BootstrapFailure::None, || panic!(
                    "a registered FX fact was ignored"
                ))
                .unwrap()
        );
        assert_eq!(fixture.db.snapshot(), without_retired_setting(before));
    }
}

both!(
    sqlite_diagnostic_identity_migration_preserves_the_legacy_evidence_graph,
    postgres_diagnostic_identity_migration_preserves_the_legacy_evidence_graph,
    diagnostic_identity_upgrade
);
fn diagnostic_identity_upgrade(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    fixture.db.install_registered_base();
    fixture.db.seed_legacy_diagnostics();
    let before = fixture.db.snapshot();
    let catalog = fixture.snapshot();
    let history =
        "SELECT string_agg(version, ',' ORDER BY version) AS value FROM __diesel_schema_migrations";
    let history = if postgres {
        history
    } else {
        "SELECT group_concat(version, ',') AS value FROM (SELECT version FROM __diesel_schema_migrations ORDER BY version)"
    };
    for fault in [
        BootstrapFailure::AfterDiagnosticAccountingSchema,
        BootstrapFailure::AfterPresetFx,
        BootstrapFailure::BeforeCommit,
        BootstrapFailure::DeferredCommit,
    ] {
        assert!(fixture.initialize(fault).is_err(), "{fault:?}");
        assert_eq!(fixture.db.snapshot(), before, "{fault:?}");
        assert_eq!(fixture.snapshot(), catalog, "{fault:?}");
        assert_eq!(fixture.db.text(history), "20261106000000");
    }
    assert!(fixture.initialize(BootstrapFailure::None).unwrap());
    assert_eq!(
        fixture.db.snapshot(),
        without_retired_setting(before.clone())
    );
    assert_eq!(fixture.db.text(history), "20261106000000,20261203000000");
    let migrated = fixture.snapshot();
    assert!(!migrated.contains("diagnostic_identity_copy_"));
    assert!(!migrated.contains("diagnostic_setting_upgrade"));
    assert!(!fixture.initialize(BootstrapFailure::None).unwrap());
    assert_eq!(fixture.snapshot(), migrated);
    assert_eq!(fixture.db.snapshot(), without_retired_setting(before));
}

fn without_retired_setting(
    mut snapshot: cyder_database::test_support::fresh::BusinessSnapshot,
) -> cyder_database::test_support::fresh::BusinessSnapshot {
    let rows = &mut snapshot.get_mut("system_setting").unwrap().1;
    assert_eq!(rows.len(), 4);
    rows.retain(|row| !row.contains("'diagnostic.consumer_key_id'"));
    assert_eq!(rows.len(), 3);
    snapshot
}

both!(
    sqlite_setting_retirement_failure_rolls_back_diagnostic_accounting,
    postgres_setting_retirement_failure_rolls_back_diagnostic_accounting,
    setting_retirement_rolls_back_migration
);
fn setting_retirement_rolls_back_migration(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    fixture.db.install_registered_base();
    fixture.db.seed_legacy_diagnostics();
    let (break_retirement, restore, failure) = if postgres {
        (
            "ALTER TABLE system_setting RENAME CONSTRAINT system_setting_setting_key_check TO blocked_retirement",
            "ALTER TABLE system_setting RENAME CONSTRAINT blocked_retirement TO system_setting_setting_key_check",
            "system_setting_setting_key_check",
        )
    } else {
        (
            "CREATE TABLE diagnostic_setting_upgrade(blocked INTEGER)",
            "DROP TABLE diagnostic_setting_upgrade",
            "diagnostic_setting_upgrade",
        )
    };
    let before = fixture.db.snapshot();
    fixture.db.execute(break_retirement);
    let blocked_data = fixture.db.snapshot();
    let catalog = fixture.snapshot();
    let error = fixture.initialize(BootstrapFailure::None).unwrap_err();
    assert!(error.contains(failure), "{error}");
    assert_eq!(fixture.db.snapshot(), blocked_data);
    assert_eq!(fixture.snapshot(), catalog);
    assert_eq!(
        fixture
            .db
            .text("SELECT version AS value FROM __diesel_schema_migrations"),
        "20261106000000"
    );
    fixture.db.execute(restore);
    assert!(
        fixture
            .initialize_with_clock(BootstrapFailure::None, || panic!(
                "base already has a committed FX fact"
            ))
            .unwrap()
    );
    assert_eq!(fixture.db.snapshot(), without_retired_setting(before));
    assert_eq!(
        fixture
            .db
            .text("SELECT max(version) AS value FROM __diesel_schema_migrations"),
        "20261203000000"
    );
    fixture.db.execute("BEGIN");
    fixture
        .db
        .rejects("INSERT INTO system_setting VALUES('diagnostic.consumer_key_id','50',0,1)");
    fixture.db.rejects(
        "UPDATE system_setting SET value_json='0' WHERE setting_key='user.max_keys_per_user'",
    );
    fixture.db.rejects(
        "UPDATE system_setting SET value_json='-1' WHERE setting_key='user.default_group_id'",
    );
    fixture.db.rejects(
        "UPDATE system_setting SET value_json='0' WHERE setting_key='fx.automatic_enabled'",
    );
    fixture.db.execute("ROLLBACK");
    assert!(!fixture.initialize(BootstrapFailure::None).unwrap());
}

#[test]
fn sqlite_rejection_preserves_file_bytes_and_journal_mode() {
    use diesel::connection::SimpleConnection;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rejected.sqlite");
    let mut conn = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    conn.batch_execute("CREATE TABLE owned(id INTEGER); INSERT INTO owned VALUES(42)")
        .unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    assert!(
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
            path.to_str().unwrap(),
            std::time::Duration::from_secs(5)
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!path.with_extension("sqlite-wal").exists());
}

#[test]
fn sqlite_initializer_rejects_callers_transaction_and_disabled_checks() {
    use diesel::connection::SimpleConnection;
    let (_directory, mut conn) = fresh::open_sqlite_file();
    conn.transaction::<_, diesel::result::Error, _>(|conn| {
        assert!(fresh::initialize_sqlite(conn, BootstrapFailure::None).is_err());
        Ok(())
    })
    .unwrap();
    conn.batch_execute("PRAGMA ignore_check_constraints=ON")
        .unwrap();
    assert!(fresh::initialize_sqlite(&mut conn, BootstrapFailure::None).is_err());
}

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_rejects_extra_types_functions_and_connection_namespace() {
    for setup in [
        "CREATE TYPE unexpected AS ENUM ('value')",
        "CREATE FUNCTION unexpected() RETURNS integer LANGUAGE sql AS 'SELECT 1'",
        "CREATE TEMP TABLE unexpected(id integer)",
        "SET search_path=pg_catalog",
    ] {
        let mut fixture = Fixture::new(true);
        fixture.db.execute(setup);
        assert_rejected_without_writes(&mut fixture);
    }
}
