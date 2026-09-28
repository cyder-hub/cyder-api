//! The User migration needs an IdGenerator-backed mapping before its SQL runs.
//! The preflight, mapping, DDL, audit, and marker are enclosed by the caller's
//! outer startup transaction.

use std::collections::BTreeMap;

use cyder_domain::{id::IdGenerator, user::Username};
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Nullable, Text},
};

use super::MigrationBootstrapResult;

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

fn failure(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    std::io::Error::other(message.into()).into()
}

fn inspect_keys(rows: Vec<KeyRow>, orphan_accounts: i64) -> MigrationBootstrapResult<Vec<i64>> {
    if orphan_accounts != 0 {
        return Err(failure(format!(
            "User migration source has {orphan_accounts} Credit Accounts without a Key root"
        )));
    }
    let mut names: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut ids = Vec::with_capacity(rows.len());
    for row in rows {
        if row.account_id.is_none() {
            return Err(failure(format!(
                "User migration source Key {} has no Credit Account",
                row.id
            )));
        }
        Username::parse(row.name.clone()).map_err(|error| {
            failure(format!(
                "User migration source Key {} has invalid username {:?}: {error}",
                row.id, row.name
            ))
        })?;
        names.entry(row.name).or_default().push(row.id);
        ids.push(row.id);
    }
    for (name, key_ids) in names {
        if key_ids.len() > 1 {
            return Err(failure(format!(
                "User migration source Key roots {:?} share username {:?}, including deleted roots",
                key_ids, name,
            )));
        }
    }
    Ok(ids)
}

pub(super) fn preflight_sqlite(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult<Vec<i64>> {
    let bad_fks = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(connection)?
        .value;
    if bad_fks != 0 {
        return Err(failure(format!(
            "User migration source has {bad_fks} foreign-key violations"
        )));
    }
    let rows = diesel::sql_query("SELECT k.id AS id,k.current_name AS name,a.id AS account_id FROM api_key k LEFT JOIN credit_account a ON a.api_key_id=k.id ORDER BY k.id")
        .load::<KeyRow>(connection)?;
    let orphan = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account a LEFT JOIN api_key k ON k.id=a.api_key_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)?.value;
    inspect_keys(rows, orphan)
}

pub(super) fn preflight_postgres(
    connection: &mut PgConnection,
) -> MigrationBootstrapResult<Vec<i64>> {
    let rows = diesel::sql_query("SELECT k.id AS id,k.current_name AS name,a.id AS account_id FROM api_key k LEFT JOIN credit_account a ON a.api_key_id=k.id ORDER BY k.id")
        .load::<KeyRow>(connection)?;
    let orphan = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account a LEFT JOIN api_key k ON k.id=a.api_key_id WHERE k.id IS NULL")
        .get_result::<CountRow>(connection)?.value;
    inspect_keys(rows, orphan)
}

pub(super) fn prepare_sqlite_map(
    connection: &mut SqliteConnection,
    keys: &[i64],
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    connection.batch_execute("CREATE TEMP TABLE user_foundation_map(api_key_id INTEGER PRIMARY KEY,user_id INTEGER NOT NULL UNIQUE);")?;
    for &api_key_id in keys {
        diesel::sql_query("INSERT INTO user_foundation_map(api_key_id,user_id) VALUES($1,$2)")
            .bind::<BigInt, _>(api_key_id)
            .bind::<BigInt, _>(generator.generate_id())
            .execute(connection)?;
    }
    Ok(())
}

pub(super) fn prepare_postgres_map(
    connection: &mut PgConnection,
    keys: &[i64],
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    connection.batch_execute("CREATE TEMP TABLE user_foundation_map(api_key_id BIGINT PRIMARY KEY,user_id BIGINT NOT NULL UNIQUE) ON COMMIT DROP;")?;
    for &api_key_id in keys {
        diesel::sql_query("INSERT INTO user_foundation_map(api_key_id,user_id) VALUES($1,$2)")
            .bind::<BigInt, _>(api_key_id)
            .bind::<BigInt, _>(generator.generate_id())
            .execute(connection)?;
    }
    Ok(())
}

fn audit_counts(
    invalid: i64,
    users: i64,
    accounts: i64,
    requests: i64,
    settlements: i64,
    expected: usize,
) -> MigrationBootstrapResult {
    if invalid != 0
        || users != expected as i64
        || accounts != users
        || requests != 0
        || settlements != 0
    {
        return Err(failure(format!(
            "User migration mapping incomplete: {users} users, {accounts} accounts, {invalid} invalid Keys, {requests} requests, {settlements} settlements"
        )));
    }
    Ok(())
}

pub(super) fn audit_sqlite(
    connection: &mut SqliteConnection,
    expected_users: usize,
) -> MigrationBootstrapResult {
    let bad_fks = diesel::sql_query("SELECT COUNT(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(&mut *connection)?
        .value;
    if bad_fks != 0 {
        return Err(failure(format!(
            "User migration has {bad_fks} foreign-key violations"
        )));
    }
    let invalid = diesel::sql_query("SELECT COUNT(*) AS value FROM api_key k LEFT JOIN users u ON u.id=k.user_id LEFT JOIN credit_account a ON a.user_id=u.id WHERE u.id IS NULL OR a.id IS NULL OR k.current_name<>u.username OR (k.deleted_at IS NOT NULL AND u.is_enabled<>0)")
        .get_result::<CountRow>(&mut *connection)?.value;
    let users = diesel::sql_query("SELECT COUNT(*) AS value FROM users")
        .get_result::<CountRow>(&mut *connection)?
        .value;
    let accounts = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account")
        .get_result::<CountRow>(&mut *connection)?
        .value;
    let requests = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id WHERE k.id IS NULL")
        .get_result::<CountRow>(&mut *connection)?.value;
    let settlements = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_settlement s LEFT JOIN request_record r ON r.record_id=s.request_record_id LEFT JOIN credit_account a ON a.id=s.credit_account_id WHERE r.user_id IS NULL OR a.user_id IS NULL OR r.user_id<>a.user_id OR s.api_key_id<>r.api_key_id")
        .get_result::<CountRow>(&mut *connection)?.value;
    audit_counts(
        invalid,
        users,
        accounts,
        requests,
        settlements,
        expected_users,
    )
}

pub(super) fn audit_postgres(
    connection: &mut PgConnection,
    expected_users: usize,
) -> MigrationBootstrapResult {
    connection.batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")?;
    let invalid = diesel::sql_query("SELECT COUNT(*) AS value FROM api_key k LEFT JOIN users u ON u.id=k.user_id LEFT JOIN credit_account a ON a.user_id=u.id WHERE u.id IS NULL OR a.id IS NULL OR k.current_name<>u.username OR (k.deleted_at IS NOT NULL AND u.is_enabled<>FALSE)")
        .get_result::<CountRow>(&mut *connection)?.value;
    let users = diesel::sql_query("SELECT COUNT(*) AS value FROM users")
        .get_result::<CountRow>(&mut *connection)?
        .value;
    let accounts = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_account")
        .get_result::<CountRow>(&mut *connection)?
        .value;
    let requests = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r LEFT JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id WHERE k.id IS NULL")
        .get_result::<CountRow>(&mut *connection)?.value;
    let settlements = diesel::sql_query("SELECT COUNT(*) AS value FROM credit_settlement s LEFT JOIN request_record r ON r.record_id=s.request_record_id LEFT JOIN credit_account a ON a.id=s.credit_account_id WHERE r.user_id IS NULL OR a.user_id IS NULL OR r.user_id<>a.user_id OR s.api_key_id<>r.api_key_id")
        .get_result::<CountRow>(&mut *connection)?.value;
    audit_counts(
        invalid,
        users,
        accounts,
        requests,
        settlements,
        expected_users,
    )
}
