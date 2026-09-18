use std::{path::PathBuf, time::Duration};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use crate::{
    DatabaseInitError, DbType, ensure_sqlite_db_file, parse_db_type, run_postgres_migrations,
    run_sqlite_migrations, validate_sqlite_schema,
};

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
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                run_postgres_migrations(&mut connection).map_err(|source| {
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
                // journal_mode=WAL changes the database header, even if no
                // migration is applied. Reject unsupported schemas before it.
                validate_sqlite_schema(&mut connection).map_err(|source| {
                    DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: source.to_string(),
                    }
                })?;
                configure_sqlite(&mut connection, &path, sqlite_busy_timeout)?;
                run_sqlite_migrations(&mut connection).map_err(|source| {
                    DatabaseInitError::Migration {
                        backend: "sqlite",
                        source: source.to_string(),
                    }
                })?;
                verify_sqlite_foreign_keys(&mut connection, &path)?;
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
