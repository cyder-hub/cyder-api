//! User login migration preparation and isolated fault-injection runner.

use cyder_domain::{
    auth::validate_manager_credential_fields, credit::AccountCurrency, id::IdGenerator,
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use uuid::Uuid;

use crate::runtime::DatabaseBackendKind;

const VERSION: &str = "20260928120000";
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
    "20260926120000",
];
const SQLITE_SQL: &str =
    include_str!("../../migrations/sqlite_r102/2026-09-28-120000_user_login/up.sql");
const POSTGRES_SQL: &str =
    include_str!("../../migrations/postgres_r102/2026-09-28-120000_user_login/up.sql");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateFailure {
    None,
    AfterDdl,
    DuplicateAdminUserId,
    DuplicateAdminAccountId,
}

#[derive(QueryableByName)]
struct VersionRow {
    #[diesel(sql_type = Text)]
    version: String,
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct ManagerRow {
    #[diesel(sql_type = Text)]
    password_verifier: String,
    #[diesel(sql_type = Text)]
    credential_epoch: String,
}

fn classify(versions: &[String]) -> Result<bool, String> {
    if versions
        .iter()
        .map(String::as_str)
        .eq(SOURCE_VERSIONS.iter().copied())
    {
        Ok(false)
    } else if versions.len() == SOURCE_VERSIONS.len() + 1
        && versions[..SOURCE_VERSIONS.len()]
            .iter()
            .map(String::as_str)
            .eq(SOURCE_VERSIONS.iter().copied())
        && versions.last().is_some_and(|value| value == VERSION)
    {
        Ok(true)
    } else {
        Err(format!(
            "User login candidate requires exact 17-step source or 18-step candidate marker; got {versions:?}"
        ))
    }
}

fn versions_sqlite(connection: &mut SqliteConnection) -> Result<Vec<String>, String> {
    diesel::sql_query("SELECT version FROM __diesel_schema_migrations ORDER BY version")
        .load::<VersionRow>(connection)
        .map(|rows| rows.into_iter().map(|row| row.version).collect())
        .map_err(|error| error.to_string())
}

fn versions_postgres(connection: &mut PgConnection) -> Result<Vec<String>, String> {
    diesel::sql_query("SELECT version FROM __diesel_schema_migrations ORDER BY version")
        .load::<VersionRow>(connection)
        .map(|rows| rows.into_iter().map(|row| row.version).collect())
        .map_err(|error| error.to_string())
}

pub(crate) fn preflight_sqlite(connection: &mut SqliteConnection) -> Result<i64, String> {
    let fk = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if fk != 0 {
        return Err(format!("17-step source has {fk} foreign-key violations"));
    }
    let occupied = diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE username='admin'")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if occupied != 0 {
        return Err("reserved admin username is occupied".into());
    }
    let managers =
        diesel::sql_query("SELECT password_verifier,credential_epoch FROM manager_credential")
            .load::<ManagerRow>(connection)
            .map_err(|error| error.to_string())?;
    for manager in &managers {
        validate_manager_credential_fields(&manager.password_verifier, &manager.credential_epoch)
            .map_err(|error| format!("invalid source Manager credential: {error}"))?;
    }
    let recovery_without_totp = diesel::sql_query("SELECT COUNT(*) AS value FROM manager_totp_recovery_code WHERE NOT EXISTS(SELECT 1 FROM manager_credential WHERE totp_secret_ciphertext IS NOT NULL)")
        .get_result::<CountRow>(connection).map_err(|error| error.to_string())?.value;
    if recovery_without_totp != 0 {
        return Err("recovery codes exist without enabled Manager TOTP".into());
    }
    Ok(managers.len() as i64)
}

pub(crate) fn preflight_postgres(connection: &mut PgConnection) -> Result<i64, String> {
    let occupied = diesel::sql_query("SELECT COUNT(*) AS value FROM users WHERE username='admin'")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if occupied != 0 {
        return Err("reserved admin username is occupied".into());
    }
    let managers =
        diesel::sql_query("SELECT password_verifier,credential_epoch FROM manager_credential")
            .load::<ManagerRow>(connection)
            .map_err(|error| error.to_string())?;
    for manager in &managers {
        validate_manager_credential_fields(&manager.password_verifier, &manager.credential_epoch)
            .map_err(|error| format!("invalid source Manager credential: {error}"))?;
    }
    let recovery_without_totp = diesel::sql_query("SELECT COUNT(*) AS value FROM manager_totp_recovery_code WHERE NOT EXISTS(SELECT 1 FROM manager_credential WHERE totp_secret_ciphertext IS NOT NULL)")
        .get_result::<CountRow>(connection).map_err(|error| error.to_string())?.value;
    if recovery_without_totp != 0 {
        return Err("recovery codes exist without enabled Manager TOTP".into());
    }
    Ok(managers.len() as i64)
}

pub fn apply(
    database_url: &str,
    backend: DatabaseBackendKind,
    currency: AccountCurrency,
    now_ms: i64,
    generator: &IdGenerator,
    failure: CandidateFailure,
) -> Result<bool, String> {
    if now_ms < 0 {
        return Err("migration timestamp must be nonnegative".into());
    }
    match backend {
        DatabaseBackendKind::Sqlite => {
            apply_sqlite(database_url, currency, now_ms, generator, failure)
        }
        DatabaseBackendKind::Postgres => {
            apply_postgres(database_url, currency, now_ms, generator, failure)
        }
    }
}

fn apply_sqlite(
    database_url: &str,
    currency: AccountCurrency,
    now_ms: i64,
    generator: &IdGenerator,
    failure: CandidateFailure,
) -> Result<bool, String> {
    let mut connection =
        SqliteConnection::establish(database_url).map_err(|error| error.to_string())?;
    if classify(&versions_sqlite(&mut connection)?)? {
        return Ok(false);
    }
    let manager_count = preflight_sqlite(&mut connection)?;
    let mut admin_id = generator.generate_id();
    let mut account_id = generator.generate_id();
    if failure == CandidateFailure::DuplicateAdminUserId {
        admin_id = diesel::sql_query("SELECT id FROM users ORDER BY id LIMIT 1")
            .get_result::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?
            .id;
    }
    if failure == CandidateFailure::DuplicateAdminAccountId {
        account_id = diesel::sql_query("SELECT id FROM credit_account ORDER BY id LIMIT 1")
            .get_result::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?
            .id;
    }
    connection
        .batch_execute("PRAGMA foreign_keys=ON; BEGIN IMMEDIATE;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        if classify(&versions_sqlite(&mut connection)?)?
            || preflight_sqlite(&mut connection)? != manager_count
        {
            return Err("17-step source changed before migration lock".into());
        }
        connection.batch_execute("CREATE TEMP TABLE user_login_parameters(admin_id INTEGER NOT NULL,account_id INTEGER NOT NULL,currency_code TEXT NOT NULL,now_ms INTEGER NOT NULL);")
            .map_err(|error| error.to_string())?;
        diesel::sql_query("INSERT INTO user_login_parameters VALUES($1,$2,$3,$4)")
            .bind::<BigInt, _>(admin_id)
            .bind::<BigInt, _>(account_id)
            .bind::<Text, _>(currency.as_str())
            .bind::<BigInt, _>(now_ms)
            .execute(&mut connection)
            .map_err(|error| error.to_string())?;
        connection
            .batch_execute(SQLITE_SQL)
            .map_err(|error| error.to_string())?;
        if failure == CandidateFailure::AfterDdl {
            return Err("injected failure after candidate DDL".into());
        }
        let ids = diesel::sql_query("SELECT id FROM users WHERE role='user'")
            .load::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?;
        for row in ids {
            diesel::sql_query("UPDATE users SET credential_epoch=$1 WHERE id=$2")
                .bind::<Text, _>(Uuid::new_v4().hyphenated().to_string())
                .bind::<BigInt, _>(row.id)
                .execute(&mut connection)
                .map_err(|error| error.to_string())?;
        }
        connection
            .batch_execute("DROP TABLE user_login_parameters;")
            .map_err(|error| error.to_string())?;
        audit_sqlite(&mut connection, manager_count)?;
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
    result?;
    finish_result?;
    Ok(true)
}

fn apply_postgres(
    database_url: &str,
    currency: AccountCurrency,
    now_ms: i64,
    generator: &IdGenerator,
    failure: CandidateFailure,
) -> Result<bool, String> {
    let mut connection =
        PgConnection::establish(database_url).map_err(|error| error.to_string())?;
    if classify(&versions_postgres(&mut connection)?)? {
        return Ok(false);
    }
    let manager_count = preflight_postgres(&mut connection)?;
    let mut admin_id = generator.generate_id();
    let mut account_id = generator.generate_id();
    if failure == CandidateFailure::DuplicateAdminUserId {
        admin_id = diesel::sql_query("SELECT id FROM users ORDER BY id LIMIT 1")
            .get_result::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?
            .id;
    }
    if failure == CandidateFailure::DuplicateAdminAccountId {
        account_id = diesel::sql_query("SELECT id FROM credit_account ORDER BY id LIMIT 1")
            .get_result::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?
            .id;
    }
    connection
        .batch_execute("BEGIN; LOCK TABLE users,manager_credential IN ACCESS EXCLUSIVE MODE;")
        .map_err(|error| error.to_string())?;
    let result = (|| -> Result<(), String> {
        if classify(&versions_postgres(&mut connection)?)?
            || preflight_postgres(&mut connection)? != manager_count
        {
            return Err("17-step source changed before migration lock".into());
        }
        connection.batch_execute("CREATE TEMP TABLE user_login_parameters(admin_id BIGINT NOT NULL,account_id BIGINT NOT NULL,currency_code TEXT NOT NULL,now_ms BIGINT NOT NULL) ON COMMIT DROP;")
            .map_err(|error| error.to_string())?;
        diesel::sql_query("INSERT INTO user_login_parameters VALUES($1,$2,$3,$4)")
            .bind::<BigInt, _>(admin_id)
            .bind::<BigInt, _>(account_id)
            .bind::<Text, _>(currency.as_str())
            .bind::<BigInt, _>(now_ms)
            .execute(&mut connection)
            .map_err(|error| error.to_string())?;
        connection
            .batch_execute(POSTGRES_SQL)
            .map_err(|error| error.to_string())?;
        if failure == CandidateFailure::AfterDdl {
            return Err("injected failure after candidate DDL".into());
        }
        let ids = diesel::sql_query("SELECT id FROM users WHERE role='user'")
            .load::<IdRow>(&mut connection)
            .map_err(|error| error.to_string())?;
        for row in ids {
            diesel::sql_query("UPDATE users SET credential_epoch=$1 WHERE id=$2")
                .bind::<Text, _>(Uuid::new_v4().hyphenated().to_string())
                .bind::<BigInt, _>(row.id)
                .execute(&mut connection)
                .map_err(|error| error.to_string())?;
        }
        audit_postgres(&mut connection, manager_count)?;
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
    result?;
    finish_result?;
    Ok(true)
}

fn audit_sqlite(connection: &mut SqliteConnection, manager_count: i64) -> Result<(), String> {
    let fk = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(&mut *connection)
        .map_err(|error| error.to_string())?
        .value;
    if fk != 0 {
        return Err(format!("candidate has {fk} foreign-key violations"));
    }
    let admin = diesel::sql_query("SELECT COUNT(*) AS value FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE u.role='admin' AND u.is_enabled=1 AND u.credential_revision=1 AND u.password_verifier IS NOT NULL AND b.available_amount_picos=0 AND b.consumed_amount_picos=0")
        .get_result::<CountRow>(connection).map_err(|error| error.to_string())?.value;
    if admin != manager_count {
        return Err(format!(
            "candidate admin/wallet count {admin} differs from source {manager_count}"
        ));
    }
    let sessions = diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if sessions != 0 {
        return Err("old Manager sessions entered new table".into());
    }
    Ok(())
}

fn audit_postgres(connection: &mut PgConnection, manager_count: i64) -> Result<(), String> {
    let admin = diesel::sql_query("SELECT COUNT(*) AS value FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE u.role='admin' AND u.is_enabled AND u.credential_revision=1 AND u.password_verifier IS NOT NULL AND b.available_amount_picos=0 AND b.consumed_amount_picos=0")
        .get_result::<CountRow>(connection).map_err(|error| error.to_string())?.value;
    if admin != manager_count {
        return Err(format!(
            "candidate admin/wallet count {admin} differs from source {manager_count}"
        ));
    }
    let sessions = diesel::sql_query("SELECT COUNT(*) AS value FROM user_auth_session")
        .get_result::<CountRow>(connection)
        .map_err(|error| error.to_string())?
        .value;
    if sessions != 0 {
        return Err("old Manager sessions entered new table".into());
    }
    Ok(())
}

pub(crate) fn prepare_sqlite_parameters(
    connection: &mut SqliteConnection,
    currency: AccountCurrency,
    now_ms: i64,
    generator: &IdGenerator,
) -> Result<i64, String> {
    if now_ms < 0 {
        return Err("migration timestamp must be nonnegative".into());
    }
    let manager_count = preflight_sqlite(connection)?;
    connection
        .batch_execute("CREATE TEMP TABLE user_login_parameters(admin_id INTEGER NOT NULL,account_id INTEGER NOT NULL,currency_code TEXT NOT NULL,now_ms INTEGER NOT NULL);")
        .map_err(|error| error.to_string())?;
    diesel::sql_query("INSERT INTO user_login_parameters VALUES($1,$2,$3,$4)")
        .bind::<BigInt, _>(generator.generate_id())
        .bind::<BigInt, _>(generator.generate_id())
        .bind::<Text, _>(currency.as_str())
        .bind::<BigInt, _>(now_ms)
        .execute(connection)
        .map_err(|error| error.to_string())?;
    Ok(manager_count)
}

pub(crate) fn finish_sqlite(
    connection: &mut SqliteConnection,
    manager_count: i64,
) -> Result<(), String> {
    let ids = diesel::sql_query("SELECT id FROM users WHERE role='user'")
        .load::<IdRow>(&mut *connection)
        .map_err(|error| error.to_string())?;
    for row in ids {
        diesel::sql_query("UPDATE users SET credential_epoch=$1 WHERE id=$2")
            .bind::<Text, _>(Uuid::new_v4().hyphenated().to_string())
            .bind::<BigInt, _>(row.id)
            .execute(&mut *connection)
            .map_err(|error| error.to_string())?;
    }
    connection
        .batch_execute("DROP TABLE user_login_parameters;")
        .map_err(|error| error.to_string())?;
    audit_sqlite(connection, manager_count)
}

pub(crate) fn prepare_postgres_parameters(
    connection: &mut PgConnection,
    currency: AccountCurrency,
    now_ms: i64,
    generator: &IdGenerator,
) -> Result<i64, String> {
    if now_ms < 0 {
        return Err("migration timestamp must be nonnegative".into());
    }
    let manager_count = preflight_postgres(connection)?;
    connection
        .batch_execute("CREATE TEMP TABLE user_login_parameters(admin_id BIGINT NOT NULL,account_id BIGINT NOT NULL,currency_code TEXT NOT NULL,now_ms BIGINT NOT NULL) ON COMMIT DROP;")
        .map_err(|error| error.to_string())?;
    diesel::sql_query("INSERT INTO user_login_parameters VALUES($1,$2,$3,$4)")
        .bind::<BigInt, _>(generator.generate_id())
        .bind::<BigInt, _>(generator.generate_id())
        .bind::<Text, _>(currency.as_str())
        .bind::<BigInt, _>(now_ms)
        .execute(connection)
        .map_err(|error| error.to_string())?;
    Ok(manager_count)
}

pub(crate) fn finish_postgres(
    connection: &mut PgConnection,
    manager_count: i64,
) -> Result<(), String> {
    let ids = diesel::sql_query("SELECT id FROM users WHERE role='user'")
        .load::<IdRow>(&mut *connection)
        .map_err(|error| error.to_string())?;
    for row in ids {
        diesel::sql_query("UPDATE users SET credential_epoch=$1 WHERE id=$2")
            .bind::<Text, _>(Uuid::new_v4().hyphenated().to_string())
            .bind::<BigInt, _>(row.id)
            .execute(&mut *connection)
            .map_err(|error| error.to_string())?;
    }
    audit_postgres(connection, manager_count)
}
