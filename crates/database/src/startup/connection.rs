use std::{path::PathBuf, time::Duration};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use crate::{
    DatabaseInitError, DbType, ensure_sqlite_db_file, parse_db_type,
    run_postgres_migrations_with_generator_and_currency, run_postgres_source_migrations_for_test,
    run_sqlite_migrations_with_generator_and_currency, run_sqlite_source_migrations_for_test,
    validate_sqlite_schema,
};
use cyder_domain::credit::AccountCurrency;
use cyder_domain::id::IdGenerator;

pub struct StartupDatabaseConnection {
    backend: StartupDatabaseBackend,
}

pub(crate) enum StartupDatabaseBackend {
    Postgres(PgConnection),
    Sqlite(SqliteConnection),
}

#[derive(QueryableByName)]
struct TextValue {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct CountValue {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

impl StartupDatabaseConnection {
    pub fn establish(
        db_url: &str,
        sqlite_busy_timeout: Duration,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_with_id_generator(db_url, sqlite_busy_timeout, &IdGenerator::new(0))
    }

    pub fn establish_with_id_generator(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        id_generator: &IdGenerator,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_with_id_generator_and_currency(
            db_url,
            sqlite_busy_timeout,
            id_generator,
            AccountCurrency::Usd,
        )
    }

    pub fn establish_with_id_generator_and_currency(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        id_generator: &IdGenerator,
        default_currency: AccountCurrency,
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                run_postgres_migrations_with_generator_and_currency(
                    &mut connection,
                    id_generator,
                    default_currency,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "postgres",
                    source: source.to_string(),
                })?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Postgres(connection),
                })
            }
            DbType::Sqlite => {
                ensure_sqlite_db_file(db_url)?;
                let path = PathBuf::from(db_url);
                let mut connection = SqliteConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::SqliteConnection {
                        path: path.clone(),
                        source: source.to_string(),
                    }
                })?;
                // journal_mode=WAL changes the database header. Reject an
                // unknown or non-contiguous migration registration first.
                validate_sqlite_schema(&mut connection).map_err(|source| {
                    DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: source.to_string(),
                    }
                })?;
                run_sqlite_migrations_with_generator_and_currency(
                    &mut connection,
                    id_generator,
                    default_currency,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "sqlite",
                    source: source.to_string(),
                })?;
                configure_sqlite(&mut connection, &path, sqlite_busy_timeout)?;
                verify_sqlite_foreign_keys(&mut connection, &path)?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Sqlite(connection),
                })
            }
        }
    }

    /// Source-schema fixture only. Production startup always uses `establish`.
    pub fn establish_source_for_test(
        db_url: &str,
        sqlite_busy_timeout: Duration,
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                run_postgres_source_migrations_for_test(&mut connection).map_err(|source| {
                    DatabaseInitError::Migration {
                        backend: "postgres",
                        source: source.to_string(),
                    }
                })?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Postgres(connection),
                })
            }
            DbType::Sqlite => {
                ensure_sqlite_db_file(db_url)?;
                let path = PathBuf::from(db_url);
                let mut connection = SqliteConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::SqliteConnection {
                        path: path.clone(),
                        source: source.to_string(),
                    }
                })?;
                run_sqlite_source_migrations_for_test(&mut connection).map_err(|source| {
                    DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: source.to_string(),
                    }
                })?;
                configure_sqlite(&mut connection, &path, sqlite_busy_timeout)?;
                verify_sqlite_foreign_keys(&mut connection, &path)?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Sqlite(connection),
                })
            }
        }
    }

    /// Historical fixtures pin the complete Source 27 boundary instead of
    /// following the production Current migration target.
    #[cfg(feature = "test-support")]
    pub fn establish_facts_only27_for_test(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        id_generator: &IdGenerator,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_facts_only27_with_currency_for_test(
            db_url,
            sqlite_busy_timeout,
            id_generator,
            AccountCurrency::Usd,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn establish_facts_only27_with_currency_for_test(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        id_generator: &IdGenerator,
        currency: AccountCurrency,
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                crate::bootstrap::run_postgres_facts_only27_with_currency_for_test(
                    &mut connection,
                    id_generator,
                    currency,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "postgres",
                    source: source.to_string(),
                })?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Postgres(connection),
                })
            }
            DbType::Sqlite => {
                ensure_sqlite_db_file(db_url)?;
                let path = PathBuf::from(db_url);
                let mut connection = SqliteConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::SqliteConnection {
                        path: path.clone(),
                        source: source.to_string(),
                    }
                })?;
                crate::bootstrap::run_sqlite_facts_only27_with_currency_for_test(
                    &mut connection,
                    id_generator,
                    currency,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "sqlite",
                    source: source.to_string(),
                })?;
                configure_sqlite(&mut connection, &path, sqlite_busy_timeout)?;
                verify_sqlite_foreign_keys(&mut connection, &path)?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Sqlite(connection),
                })
            }
        }
    }

    /// Frozen28 startup adapter for historical migration/cipher tests only.
    /// This never follows product Current and never creates compatibility tables.
    #[cfg(any(test, feature = "test-support"))]
    pub fn establish_phase1_with_currency_for_test(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        id_generator: &IdGenerator,
        currency: AccountCurrency,
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                crate::bootstrap::database_refactor_phase1::postgres::apply(
                    &mut connection,
                    id_generator,
                    currency,
                    chrono::Utc::now().timestamp_millis(),
                    crate::bootstrap::database_refactor_phase1::prepare::FailurePoint::None,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "postgres",
                    source: source.to_string(),
                })?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Postgres(connection),
                })
            }
            DbType::Sqlite => {
                ensure_sqlite_db_file(db_url)?;
                let path = PathBuf::from(db_url);
                let mut connection = SqliteConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::SqliteConnection {
                        path: path.clone(),
                        source: source.to_string(),
                    }
                })?;
                crate::bootstrap::database_refactor_phase1::sqlite::apply(
                    &mut connection,
                    id_generator,
                    currency,
                    chrono::Utc::now().timestamp_millis(),
                    crate::bootstrap::database_refactor_phase1::prepare::FailurePoint::None,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "sqlite",
                    source: source.to_string(),
                })?;
                configure_sqlite(&mut connection, &path, sqlite_busy_timeout)?;
                verify_sqlite_foreign_keys(&mut connection, &path)?;
                Ok(Self {
                    backend: StartupDatabaseBackend::Sqlite(connection),
                })
            }
        }
    }

    /// Opens an already-applied 18-step User-login candidate without invoking
    /// the 17-step production migrator. Test fixtures own the database.
    #[cfg(feature = "test-support")]
    pub fn establish_user_login_candidate_for_test(
        db_url: &str,
    ) -> Result<Self, DatabaseInitError> {
        const MARKER: &str = "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version='20260928120000'";
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                let count = diesel::sql_query(MARKER)
                    .get_result::<CountValue>(&mut connection)
                    .map_err(|source| DatabaseInitError::Migration {
                        backend: "postgres",
                        source: source.to_string(),
                    })?
                    .count;
                if count != 1 {
                    return Err(DatabaseInitError::Migration {
                        backend: "postgres",
                        source: "User login candidate marker is missing".into(),
                    });
                }
                Ok(Self {
                    backend: StartupDatabaseBackend::Postgres(connection),
                })
            }
            DbType::Sqlite => {
                let path = PathBuf::from(db_url);
                let mut connection = SqliteConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::SqliteConnection {
                        path,
                        source: source.to_string(),
                    }
                })?;
                let count = diesel::sql_query(MARKER)
                    .get_result::<CountValue>(&mut connection)
                    .map_err(|source| DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: source.to_string(),
                    })?
                    .count;
                if count != 1 {
                    return Err(DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: "User login candidate marker is missing".into(),
                    });
                }
                Ok(Self {
                    backend: StartupDatabaseBackend::Sqlite(connection),
                })
            }
        }
    }

    pub(crate) fn backend_mut(&mut self) -> &mut StartupDatabaseBackend {
        &mut self.backend
    }

    #[cfg(test)]
    pub(crate) fn sqlite_connection(&mut self) -> Option<&mut SqliteConnection> {
        match &mut self.backend {
            StartupDatabaseBackend::Sqlite(connection) => Some(connection),
            StartupDatabaseBackend::Postgres(_) => None,
        }
    }
}

fn configure_sqlite(
    connection: &mut SqliteConnection,
    path: &PathBuf,
    busy_timeout: Duration,
) -> Result<(), DatabaseInitError> {
    let busy_timeout_ms = u64::try_from(busy_timeout.as_millis()).unwrap_or(u64::MAX);
    connection
        .batch_execute(&format!(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = {busy_timeout_ms};"
        ))
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.clone(),
            source: source.to_string(),
        })?;

    let journal_mode = diesel::sql_query("SELECT journal_mode AS value FROM pragma_journal_mode")
        .get_result::<TextValue>(connection)
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.clone(),
            source: source.to_string(),
        })?;
    let foreign_keys = diesel::sql_query("SELECT foreign_keys AS count FROM pragma_foreign_keys")
        .get_result::<CountValue>(connection)
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.clone(),
            source: source.to_string(),
        })?;
    if !journal_mode.value.eq_ignore_ascii_case("wal") || foreign_keys.count != 1 {
        return Err(DatabaseInitError::SqlitePragma {
            path: path.clone(),
            source: format!(
                "sqlite startup pragmas were not applied (journal_mode={}, foreign_keys={})",
                journal_mode.value, foreign_keys.count
            ),
        });
    }
    Ok(())
}

fn verify_sqlite_foreign_keys(
    connection: &mut SqliteConnection,
    path: &PathBuf,
) -> Result<(), DatabaseInitError> {
    let violations = diesel::sql_query("SELECT COUNT(*) AS count FROM pragma_foreign_key_check")
        .get_result::<CountValue>(connection)
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.clone(),
            source: source.to_string(),
        })?
        .count;
    if violations != 0 {
        return Err(DatabaseInitError::SqliteForeignKeyCheck {
            path: path.clone(),
            violations,
        });
    }
    Ok(())
}
