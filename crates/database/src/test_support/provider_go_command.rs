//! Explicit frozen31 fixtures and isolated Current32 probes.
use super::{TestDatabase, test_id_generator};
pub use crate::bootstrap::provider_go_command::{
    FailurePoint, MigrationCode, MigrationError, TARGET_MANIFEST, VERSION,
};
use cyder_domain::credit::AccountCurrency;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};
pub const POSTGRES_DATABASE: &str = "cyder_provider_go_command_test";
pub const AT: i64 = 1_800_000_000_000;
pub fn validate_postgres_url(url: &str) -> Result<(), String> {
    let prefix = url
        .strip_suffix(&format!("/{POSTGRES_DATABASE}"))
        .ok_or("Provider32 requires its dedicated database")?;
    TestDatabase::validate_phase1_postgres_url(&format!(
        "{prefix}/cyder_database_refactor_phase1_test"
    ))
}
pub fn reset_postgres(url: &str) -> PgConnection {
    validate_postgres_url(url).unwrap();
    let mut c = PgConnection::establish(url).unwrap();
    #[derive(QueryableByName)]
    struct Identity {
        #[diesel(sql_type=Text)]
        database_name: String,
        #[diesel(sql_type=Text)]
        user_name: String,
        #[diesel(sql_type=Text)]
        version: String,
    }
    let identity=diesel::sql_query("SELECT current_database()::text AS database_name,current_user::text AS user_name,current_setting('server_version_num')::text AS version").get_result::<Identity>(&mut c).unwrap();
    validate_postgres_identity(
        &identity.database_name,
        &identity.user_name,
        &identity.version,
    )
    .unwrap();
    c.batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public")
        .unwrap();
    c
}
pub fn validate_postgres_identity(database: &str, user: &str, version: &str) -> Result<(), String> {
    if database != POSTGRES_DATABASE
        || user != "postgres"
        || !version.parse::<u32>().is_ok_and(|n| n / 10000 == 17)
    {
        return Err(
            "Provider32 requires its dedicated postgres-owned PostgreSQL17 database".into(),
        );
    }
    Ok(())
}
pub async fn source31_sqlite(file: &str) -> TestDatabase {
    let db = super::source30::empty_sqlite(file).await;
    super::v24_migration::current_sqlite(
        &mut SqliteConnection::establish(db.database_url()).unwrap(),
        AT,
        super::v24_migration::FailurePoint::None,
    )
    .unwrap();
    db
}
pub async fn source31_postgres(url: &str) -> TestDatabase {
    let mut c = reset_postgres(url);
    super::v24_migration::current_postgres(&mut c, AT, super::v24_migration::FailurePoint::None)
        .unwrap();
    drop(c);
    TestDatabase::from_existing_postgres(url).await
}
pub async fn source30_postgres(url: &str) -> TestDatabase {
    let mut c = reset_postgres(url);
    crate::bootstrap::current::postgres_at(
        &mut c,
        test_id_generator(),
        AccountCurrency::Usd,
        AT,
        crate::bootstrap::database_refactor_phase3::FailurePoint::None,
    )
    .unwrap();
    drop(c);
    TestDatabase::from_existing_postgres(url).await
}
pub fn current_sqlite(c: &mut SqliteConnection, fault: FailurePoint) -> Result<(), String> {
    crate::bootstrap::current::sqlite_provider32_at(
        c,
        test_id_generator(),
        AccountCurrency::Usd,
        AT,
        fault,
    )
    .map_err(|e| e.to_string())
}
pub fn current_postgres(c: &mut PgConnection, fault: FailurePoint) -> Result<(), String> {
    crate::bootstrap::current::postgres_provider32_at(
        c,
        test_id_generator(),
        AccountCurrency::Usd,
        AT,
        fault,
    )
    .map_err(|e| e.to_string())
}
pub fn postgres_catalog(c: &mut PgConnection) -> serde_json::Value {
    crate::bootstrap::provider_go_command::postgres::target_catalog(c).unwrap()
}
