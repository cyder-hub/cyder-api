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

    fn initialize(&mut self, fault: BootstrapFailure) -> Result<bool, String> {
        match &mut self.db {
            Database::Sqlite(conn) => fresh::initialize_sqlite(conn, fault),
            Database::Postgres(conn) => fresh::initialize_postgres(conn, fault),
        }
    }

    pub(super) async fn runtime(&mut self) -> Arc<cyder_database::runtime::DatabaseRuntime> {
        self.initialize(BootstrapFailure::None).unwrap();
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
        cyder_database::startup::StartupDatabaseConnection::establish(
            &self.url,
            std::time::Duration::from_secs(10),
        )
        .unwrap()
    }

    pub(super) async fn repository(&mut self) -> cyder_database::TestDatabase {
        self.initialize(BootstrapFailure::None).unwrap();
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
    assert_eq!(fixture.initialize(BootstrapFailure::None).unwrap(), true);
    assert_eq!(fixture.object_count(), "44");
    assert_eq!(
        fixture
            .db
            .text("SELECT version AS value FROM __diesel_schema_migrations"),
        "20261106000000"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"),
        "1"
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
        ("diagnostic.consumer_key_id", "null"),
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
        .filter(|table| *table != "system_setting")
    {
        assert_eq!(
            fixture.db.text(&format!(
                "SELECT CAST(count(*) AS TEXT) AS value FROM {table}"
            )),
            "0"
        );
    }
    fixture.db.execute("UPDATE system_setting SET value_json='7',revision=1,updated_at=updated_at+1 WHERE setting_key='user.max_keys_per_user'");
    let saved = fixture.db.text("SELECT CAST(updated_at AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'");
    let trace = trace(&mut fixture.db);
    assert!(!fixture.initialize(BootstrapFailure::None).unwrap());
    let queries = trace.lock().unwrap().join("\n").to_ascii_lowercase();
    assert!(!queries.contains("foreign_key_check") && !queries.contains("integrity_check"));
    assert!(!queries.contains("access exclusive") && !queries.contains("validate constraint"));
    assert!(!queries.contains("insert into") && !queries.contains("update system_setting"));
    assert!(!queries.contains("from request_record") && !queries.contains("from users"));
    if postgres {
        assert!(queries.contains("pg_advisory_xact_lock(731702201,0)"));
    } else {
        assert!(queries.contains("begin immediate"));
    }
    assert_eq!(fixture.db.text("SELECT value_json AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'"), "7");
    assert_eq!(fixture.db.text("SELECT CAST(updated_at AS TEXT) AS value FROM system_setting WHERE setting_key='user.max_keys_per_user'"), saved);
    fixture
        .db
        .execute("DELETE FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'");
    assert!(fixture.initialize(BootstrapFailure::None).is_err());
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM system_setting"),
        "3"
    );
}

both!(
    sqlite_empty_diesel_marker_is_accepted,
    postgres_empty_diesel_marker_is_accepted,
    empty_marker
);
fn empty_marker(postgres: bool) {
    let mut fixture = Fixture::new(postgres);
    fixture.marker();
    assert!(fixture.initialize(BootstrapFailure::None).unwrap());
}

both!(
    sqlite_faults_roll_back_base_settings_and_registration,
    postgres_faults_roll_back_base_settings_and_registration,
    faults
);
fn faults(postgres: bool) {
    for marker in [false, true] {
        for fault in [
            BootstrapFailure::AfterMigration,
            BootstrapFailure::AfterSettings,
            BootstrapFailure::BeforeCommit,
            BootstrapFailure::DeferredCommit,
        ] {
            let mut fixture = Fixture::new(postgres);
            if marker {
                fixture.marker();
            }
            let before = fixture.snapshot();
            assert!(fixture.initialize(fault).is_err(), "{fault:?}");
            assert_eq!(fixture.snapshot(), before);
            assert_eq!(fixture.object_count(), if marker { "1" } else { "0" });
            if marker {
                assert_eq!(
                    fixture.db.text(
                        "SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"
                    ),
                    "0"
                );
            }
            assert!(fixture.initialize(BootstrapFailure::None).unwrap());
        }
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
        "CREATE TABLE __diesel_schema_migrations(version TEXT)",
        "CREATE TABLE __diesel_schema_migrations(version VARCHAR(50) PRIMARY KEY NOT NULL,run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,CHECK(length(version)>0))",
        "CREATE TABLE __diesel_schema_migrations(version VARCHAR(50) PRIMARY KEY NOT NULL,run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,UNIQUE(run_on))",
        "CREATE TABLE __diesel_schema_migrations(version VARCHAR(50) PRIMARY KEY NOT NULL,run_on TIMESTAMP DEFAULT CURRENT_TIMESTAMP)",
    ] {
        let mut fixture = Fixture::new(postgres);
        fixture.db.execute(setup);
        assert_rejected_without_writes(&mut fixture);
    }
    for versions in [
        "('20260916090000')",
        "('unknown')",
        "('20261106000000'),('20261106000001')",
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
                || upper.starts_with("BEGIN")
                || upper == "ROLLBACK",
            "rejection performed a non-read-only operation: {query}"
        );
    }
    assert_eq!(fixture.snapshot(), before);
    error
}

both!(
    sqlite_rejects_old_provider_channel_check,
    postgres_rejects_old_provider_channel_check,
    old_provider_channel_check
);
fn old_provider_channel_check(postgres: bool) {
    const OLD_VALUES: &str = "'OPENAI','ANTHROPIC','GEMINI','VERTEX_AI','OPENAI_COMPATIBLE','RESPONSES_COMPATIBLE','ANTHROPIC_COMPATIBLE','GEMINI_COMPATIBLE','DEEPSEEK','CLINEPASS','CLIPROXYAPI','SILICONFLOW','OPENROUTER','OPENCODE_ZEN','XAI','NEW_API','OPENCODE_GO','COMMAND_CODE'";
    let mut fixture = Fixture::new(postgres);
    if postgres {
        assert!(fixture.initialize(BootstrapFailure::None).unwrap());
        fixture.db.execute(&format!(
            "ALTER TABLE provider_version ADD CONSTRAINT provider_version_channel_type_check CHECK (channel_type IN ({OLD_VALUES}))"
        ));
    } else {
        fixture.db.execute(&fresh::SQLITE_BASE.replace(
            "channel_type TEXT NOT NULL,",
            &format!("channel_type TEXT NOT NULL CHECK (channel_type IN ({OLD_VALUES})),"),
        ));
        fixture.marker();
        fixture.db.execute(
            "INSERT INTO __diesel_schema_migrations(version) VALUES ('20261106000000');
             INSERT INTO system_setting(setting_key,value_json,revision,updated_at) VALUES
             ('user.max_keys_per_user','5',0,1),('user.default_group_id','null',0,1),
             ('fx.automatic_enabled','true',0,1),('diagnostic.consumer_key_id','null',0,1)",
        );
    }
    fixture.db.execute(
        "BEGIN;
         INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at)
         VALUES(100,101,'fixture','Retained provider',0,1,1);
         INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
         VALUES(101,100,true,'QUEUE',1,'OPENAI_COMPATIBLE','{}');
         COMMIT",
    );
    let read = "SELECT p.name || ':' || v.channel_type || ':' || v.config_json AS value
                FROM provider p JOIN provider_version v ON p.current_version_id=v.id";
    let marker = "SELECT version AS value FROM __diesel_schema_migrations";
    assert_eq!(fixture.db.text(marker), "20261106000000");
    assert_eq!(
        fixture.db.text(read),
        "Retained provider:OPENAI_COMPATIBLE:{}"
    );
    let catalog_field = if postgres {
        "constraints"
    } else {
        "SQLite definitions"
    };
    assert_eq!(
        assert_rejected_without_writes(&mut fixture),
        format!("database catalog does not match the new base: {catalog_field}")
    );
    assert_eq!(fixture.db.text(marker), "20261106000000");
    assert_eq!(
        fixture.db.text(read),
        "Retained provider:OPENAI_COMPATIBLE:{}"
    );
}

both!(
    sqlite_rejects_drifted_complete_base,
    postgres_rejects_drifted_complete_base,
    drift
);
fn drift(postgres: bool) {
    for mutation in [
        "ALTER TABLE users ADD COLUMN unexpected INTEGER",
        "DROP INDEX idx_api_key_user",
        "CREATE VIEW unexpected_view AS SELECT 1 AS id",
    ] {
        let mut fixture = Fixture::new(postgres);
        assert!(fixture.initialize(BootstrapFailure::None).unwrap());
        fixture.db.execute(mutation);
        assert_rejected_without_writes(&mut fixture);
    }
    let mut fixture = Fixture::new(postgres);
    assert!(fixture.initialize(BootstrapFailure::None).unwrap());
    fixture.db.execute(if postgres {
        "ALTER FUNCTION json_text_valid(TEXT) RENAME TO invalid_json_text_valid"
    } else {
        "DROP TRIGGER trg_admin_no_delete"
    });
    assert_rejected_without_writes(&mut fixture);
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
        "4"
    );
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"),
        "1"
    );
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
        cyder_database::startup::StartupDatabaseConnection::establish(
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

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_rejects_inactive_constraints_and_unlogged_marker() {
    let mut fixture = Fixture::new(true);
    fixture.marker();
    fixture
        .db
        .execute("ALTER TABLE __diesel_schema_migrations SET UNLOGGED");
    assert_rejected_without_writes(&mut fixture);
    drop(fixture);
    let mut fixture = Fixture::new(true);
    fixture.initialize(BootstrapFailure::None).unwrap();
    fixture
        .db
        .execute("ALTER TABLE api_key DISABLE TRIGGER ALL");
    assert_rejected_without_writes(&mut fixture);
}
