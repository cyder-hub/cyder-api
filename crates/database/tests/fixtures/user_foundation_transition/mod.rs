//! Explicit test runner for the registered User migration over source fixtures.

pub mod v19;

/// Independent audit storage for frozen Manager authentication fixtures.
/// These adjuncts do not register a current product migration prefix.
pub async fn install_operation_audit_for_test(database: &cyder_database::TestDatabase) {
    let sql = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            include_str!("../../../migrations/sqlite_r102/2026-10-02-090000_operation_audit/up.sql")
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => include_str!(
            "../../../migrations/postgres_r102/2026-10-02-090000_operation_audit/up.sql"
        ),
    };
    database.execute_batch(sql).await.expect("audit fixture");
}

/// Current projection tables over a deliberately frozen source fixture.
/// Only rebuildable projections reset; User/financial facts and auth remain.
pub async fn install_current_statistics_for_test(database: &cyder_database::TestDatabase) {
    let sql = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => concat!(
            include_str!(
                "../../../migrations/sqlite_r102/2026-10-01-130000_self_statistics/up.sql"
            ),
            "\n",
            include_str!(
                "../../../migrations/sqlite_r102/2026-10-03-100000_operations_statistics/up.sql"
            )
        ),
        cyder_database::runtime::DatabaseBackendKind::Postgres => concat!(
            include_str!(
                "../../../migrations/postgres_r102/2026-10-01-130000_self_statistics/up.sql"
            ),
            "\n",
            include_str!(
                "../../../migrations/postgres_r102/2026-10-03-100000_operations_statistics/up.sql"
            )
        ),
    };
    database
        .execute_batch(sql)
        .await
        .expect("current statistics fixture");
    database.use_installed_statistics_epoch_for_test();
    database
        .install_statistics_summary_adjunct_for_test()
        .expect("current statistics summary fixture");
}

/// Current V20 adjunct dependency for tests deliberately retaining their
/// frozen 17-step accounting baseline. Production never probes or adapts it.
pub async fn install_sensitive_content_for_test(database: &cyder_database::TestDatabase) {
    let sql = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => include_str!(
            "../../../migrations/sqlite_r102/2026-09-30-120000_sensitive_content/up.sql"
        ),
        cyder_database::runtime::DatabaseBackendKind::Postgres => include_str!(
            "../../../migrations/postgres_r102/2026-09-30-120000_sensitive_content/up.sql"
        ),
    };
    database
        .execute_batch(sql)
        .await
        .expect("current V20 sensitive summary fixture");
}

/// Legacy source-Schema tests exercise current User Key commands without
/// upgrading their frozen migration baseline. Install only the new singleton
/// policy table those commands require; this is never a production fallback.
pub async fn install_key_policy_for_test(database: &cyder_database::TestDatabase, limit: i32) {
    assert!(limit > 0);
    database.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS user_key_policy (id INTEGER PRIMARY KEY CHECK(id=1),max_keys_per_user INTEGER NOT NULL CHECK(max_keys_per_user>0),revision BIGINT NOT NULL CHECK(revision>=0),updated_at BIGINT NOT NULL CHECK(updated_at>=0));\
         INSERT INTO user_key_policy(id,max_keys_per_user,revision,updated_at) VALUES(1,{limit},0,0)\
         ON CONFLICT(id) DO UPDATE SET max_keys_per_user=excluded.max_keys_per_user"
    )).await.expect("test Key policy fixture");
}

/// Current fixture configuration uses the actual closed setting and its CAS.
pub async fn install_current_key_policy_for_test(
    database: &cyder_database::TestDatabase,
    limit: i64,
) {
    let runtime = database.runtime();
    let policy = cyder_database::user_key_policy::UserKeyPolicyRepository::get(&runtime)
        .await
        .unwrap();
    cyder_database::user_key_policy::UserKeyPolicyRepository::update(
        &runtime,
        policy.revision(),
        limit,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
}

/// Explicitly advances a synthetic Source User fixture for current Key-service tests.
/// Frozen migration/evidence fixtures continue to use `apply` without this helper.
pub async fn upgrade_current_for_key_tests(database: &cyder_database::TestDatabase) {
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture',credential_epoch='00000000-0000-4000-8000-000000000001'").await.unwrap();
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(), std::time::Duration::from_secs(5), database.runtime().id_generator().as_ref(), cyder_domain::credit::AccountCurrency::Usd,
    ).expect("owned Source Key fixture must upgrade to Current before service tests"));
}

use std::collections::BTreeMap;

use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use cyder_domain::user::Username;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Nullable, Text},
};

pub const VERSION: &str = "20260926120000";
const SQLITE_SQL: &str =
    include_str!("../../../migrations/sqlite_r102/2026-09-26-120000_user_foundation/up.sql");
const POSTGRES_SQL: &str =
    include_str!("../../../migrations/postgres_r102/2026-09-26-120000_user_foundation/up.sql");
const SOURCE_VERSIONS: &[&str] = &[
    "20260916090000",
    "20260918090000",
    "20260919090000",
    "20260920090000",
    "20260920100000",
    "20260921090000",
    "20260921100000",
    "20260921110000",
    "20260922090000",
    "20260922100000",
    "20260923100000",
    "20260923110000",
    "20260923120000",
    "20260924120000",
    "20260924130000",
    "20260924140000",
];

#[derive(QueryableByName)]
struct MarkerRow {
    #[diesel(sql_type = Text)]
    version: String,
}

#[derive(QueryableByName)]
struct KeyRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    account_id: Option<i64>,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

fn source_versions<C>(connection: &mut C) -> Result<Vec<String>, String>
where
    C: Connection,
    diesel::query_builder::SqlQuery: diesel::query_dsl::LoadQuery<'static, C, MarkerRow>,
{
    diesel::sql_query("SELECT version FROM __diesel_schema_migrations ORDER BY version")
        .load::<MarkerRow>(connection)
        .map(|rows| rows.into_iter().map(|row| row.version).collect())
        .map_err(|error| format!("source migration registration unavailable: {error}"))
}

fn classify_source(versions: &[String]) -> Result<bool, String> {
    let expected = SOURCE_VERSIONS
        .iter()
        .map(|value| (*value).to_owned())
        .collect::<Vec<_>>();
    if versions == expected {
        Ok(false)
    } else if versions.len() == expected.len() + 1
        && versions[..expected.len()] == expected
        && versions.last().is_some_and(|version| version == VERSION)
    {
        Ok(true)
    } else {
        Err(format!(
            "unsupported User migration source {:?}; required exact 16-step tail {}",
            versions,
            SOURCE_VERSIONS.last().unwrap()
        ))
    }
}

fn inspect_keys(rows: Vec<KeyRow>, orphan_accounts: i64) -> Result<Vec<i64>, String> {
    if orphan_accounts != 0 {
        return Err(format!(
            "source has {orphan_accounts} Credit Accounts without a Key root"
        ));
    }
    let mut names: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        if row.account_id.is_none() {
            return Err(format!("Key {} has no Credit Account", row.id));
        }
        Username::parse(row.name.clone()).map_err(|error| {
            format!(
                "Key {} has invalid username {:?}: {error}",
                row.id, row.name
            )
        })?;
        names.entry(row.name).or_default().push(row.id);
        ids.push(row.id);
    }
    for (name, key_ids) in names {
        if key_ids.len() > 1 {
            return Err(format!(
                "Key roots {:?} share username {:?}, including deleted roots",
                key_ids, name
            ));
        }
    }
    Ok(ids)
}

fn preflight_sqlite(connection: &mut SqliteConnection) -> Result<Vec<i64>, String> {
    let bad_fks = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if bad_fks != 0 {
        return Err(format!("source has {bad_fks} foreign-key violations"));
    }
    let rows = diesel::sql_query("SELECT k.id AS id,k.current_name AS name,a.id AS account_id FROM api_key k LEFT JOIN credit_account a ON a.api_key_id=k.id ORDER BY k.id")
        .load::<KeyRow>(connection)
        .map_err(|error| error.to_string())?;
    let orphan = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account a LEFT JOIN api_key k ON k.id=a.api_key_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    inspect_keys(rows, orphan)
}

fn preflight_postgres(connection: &mut PgConnection) -> Result<Vec<i64>, String> {
    let rows = diesel::sql_query("SELECT k.id AS id,k.current_name AS name,a.id AS account_id FROM api_key k LEFT JOIN credit_account a ON a.api_key_id=k.id ORDER BY k.id")
        .load::<KeyRow>(connection)
        .map_err(|error| error.to_string())?;
    let orphan = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account a LEFT JOIN api_key k ON k.id=a.api_key_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    inspect_keys(rows, orphan)
}

fn audit_sqlite(connection: &mut SqliteConnection, expected_users: usize) -> Result<(), String> {
    let bad_fks = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if bad_fks != 0 {
        return Err(format!("candidate has {bad_fks} foreign-key violations"));
    }
    let invalid = diesel::sql_query("SELECT COUNT(*) AS value FROM api_key k LEFT JOIN users u ON u.id=k.user_id LEFT JOIN credit_account a ON a.user_id=u.id WHERE u.id IS NULL OR a.id IS NULL OR k.current_name<>u.username OR (k.deleted_at IS NOT NULL AND u.is_enabled<>0)")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let count = diesel::sql_query("SELECT COUNT(*) AS value FROM users")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let account_count = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let request_mismatch = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let settlement_mismatch = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_settlement s LEFT JOIN request_record r ON r.record_id=s.request_record_id LEFT JOIN credit_account a ON a.id=s.credit_account_id WHERE r.user_id IS NULL OR a.user_id IS NULL OR r.user_id<>a.user_id OR s.api_key_id<>r.api_key_id")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if invalid != 0
        || count != expected_users as i64
        || account_count != count
        || request_mismatch != 0
        || settlement_mismatch != 0
    {
        return Err(format!(
            "candidate mapping incomplete: {count} users, {account_count} accounts, {invalid} invalid Keys, {request_mismatch} requests, {settlement_mismatch} settlements"
        ));
    }
    Ok(())
}

fn audit_postgres(connection: &mut PgConnection, expected_users: usize) -> Result<(), String> {
    connection
        .batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")
        .map_err(|error| error.to_string())?;
    let invalid = diesel::sql_query("SELECT COUNT(*) AS value FROM api_key k LEFT JOIN users u ON u.id=k.user_id LEFT JOIN credit_account a ON a.user_id=u.id WHERE u.id IS NULL OR a.id IS NULL OR k.current_name<>u.username OR (k.deleted_at IS NOT NULL AND u.is_enabled<>FALSE)")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let count = diesel::sql_query("SELECT COUNT(*) AS value FROM users")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let account_count = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let request_mismatch = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    let settlement_mismatch = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_settlement s LEFT JOIN request_record r ON r.record_id=s.request_record_id LEFT JOIN credit_account a ON a.id=s.credit_account_id WHERE r.user_id IS NULL OR a.user_id IS NULL OR r.user_id<>a.user_id OR s.api_key_id<>r.api_key_id")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if invalid != 0
        || count != expected_users as i64
        || account_count != count
        || request_mismatch != 0
        || settlement_mismatch != 0
    {
        return Err(format!(
            "candidate mapping incomplete: {count} users, {account_count} accounts, {invalid} invalid Keys, {request_mismatch} requests, {settlement_mismatch} settlements"
        ));
    }
    Ok(())
}

pub fn apply(database: &TestDatabase, inject_failure: bool) -> Result<bool, String> {
    apply_with_failure(
        database,
        if inject_failure {
            FailurePoint::AfterDdl
        } else {
            FailurePoint::None
        },
    )
}

pub fn apply_with_duplicate_user_ids(database: &TestDatabase) -> Result<bool, String> {
    apply_with_failure(database, FailurePoint::DuplicateIds)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FailurePoint {
    None,
    AfterDdl,
    DuplicateIds,
}

fn apply_with_failure(database: &TestDatabase, failure: FailurePoint) -> Result<bool, String> {
    match database.backend() {
        DatabaseBackendKind::Sqlite => apply_sqlite(database, failure),
        DatabaseBackendKind::Postgres => apply_postgres(database, failure),
    }
}

fn apply_sqlite(database: &TestDatabase, failure: FailurePoint) -> Result<bool, String> {
    let mut connection =
        SqliteConnection::establish(database.database_url()).map_err(|error| error.to_string())?;
    if classify_source(&source_versions(&mut connection)?)? {
        return Ok(false);
    }
    let keys = preflight_sqlite(&mut connection)?;
    let mut mappings = keys
        .iter()
        .map(|key_id| (*key_id, database.runtime().id_generator().generate_id()))
        .collect::<Vec<_>>();
    if failure == FailurePoint::DuplicateIds && mappings.len() > 1 {
        mappings[1].1 = mappings[0].1;
    }
    connection
        .batch_execute("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; BEGIN IMMEDIATE;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        if classify_source(&source_versions(&mut connection)?)?
            || preflight_sqlite(&mut connection)? != keys
        {
            return Err("User migration source changed before transaction lock".into());
        }
        connection
            .batch_execute("CREATE TEMP TABLE user_foundation_map(api_key_id INTEGER PRIMARY KEY,user_id INTEGER NOT NULL UNIQUE);")
            .map_err(|error| error.to_string())?;
        for (api_key_id, user_id) in &mappings {
            diesel::sql_query("INSERT INTO user_foundation_map(api_key_id,user_id) VALUES($1,$2)")
                .bind::<BigInt, _>(*api_key_id)
                .bind::<BigInt, _>(*user_id)
                .execute(&mut connection)
                .map_err(|error| error.to_string())?;
        }
        connection
            .batch_execute(SQLITE_SQL)
            .map_err(|error| error.to_string())?;
        if failure == FailurePoint::AfterDdl {
            connection
                .batch_execute("INSERT INTO nonexistent_user_foundation_failure VALUES(1);")
                .map_err(|error| error.to_string())?;
        }
        audit_sqlite(&mut connection, keys.len())?;
        connection
            .batch_execute("DROP TABLE user_foundation_map;")
            .map_err(|error| error.to_string())?;
        connection
            .batch_execute(&format!(
                "INSERT INTO __diesel_schema_migrations(version) VALUES('{VERSION}');"
            ))
            .map_err(|error| error.to_string())?;
        Ok(())
    })();
    let finish = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
    let finish_result = connection
        .batch_execute(finish)
        .map_err(|error| error.to_string());
    connection
        .batch_execute("PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;")
        .map_err(|error| error.to_string())?;
    result?;
    finish_result?;
    Ok(true)
}

fn apply_postgres(database: &TestDatabase, failure: FailurePoint) -> Result<bool, String> {
    let mut connection =
        PgConnection::establish(database.database_url()).map_err(|error| error.to_string())?;
    if classify_source(&source_versions(&mut connection)?)? {
        return Ok(false);
    }
    let keys = preflight_postgres(&mut connection)?;
    let mut mappings = keys
        .iter()
        .map(|key_id| (*key_id, database.runtime().id_generator().generate_id()))
        .collect::<Vec<_>>();
    if failure == FailurePoint::DuplicateIds && mappings.len() > 1 {
        mappings[1].1 = mappings[0].1;
    }
    connection
        .batch_execute("BEGIN;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        if classify_source(&source_versions(&mut connection)?)?
            || preflight_postgres(&mut connection)? != keys
        {
            return Err("User migration source changed before transaction lock".into());
        }
        connection.batch_execute("CREATE TEMP TABLE user_foundation_map(api_key_id BIGINT PRIMARY KEY,user_id BIGINT NOT NULL UNIQUE) ON COMMIT DROP;")
            .map_err(|error| error.to_string())?;
        for (api_key_id, user_id) in &mappings {
            diesel::sql_query("INSERT INTO user_foundation_map(api_key_id,user_id) VALUES($1,$2)")
                .bind::<BigInt, _>(*api_key_id)
                .bind::<BigInt, _>(*user_id)
                .execute(&mut connection)
                .map_err(|error| error.to_string())?;
        }
        connection
            .batch_execute(POSTGRES_SQL)
            .map_err(|error| error.to_string())?;
        if failure == FailurePoint::AfterDdl {
            connection
                .batch_execute("INSERT INTO nonexistent_user_foundation_failure VALUES(1);")
                .map_err(|error| error.to_string())?;
        }
        audit_postgres(&mut connection, keys.len())?;
        connection
            .batch_execute(&format!(
                "INSERT INTO __diesel_schema_migrations(version) VALUES('{VERSION}');"
            ))
            .map_err(|error| error.to_string())?;
        Ok(())
    })();
    let finish_result = connection
        .batch_execute(if result.is_ok() { "COMMIT" } else { "ROLLBACK" })
        .map_err(|error| error.to_string());
    result?;
    finish_result?;
    Ok(true)
}
