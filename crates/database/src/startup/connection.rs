use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use cyder_domain::id::IdGenerator;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};

use crate::bootstrap::{BootstrapFailure, PresetFxSeed, initialize_postgres, initialize_sqlite};
use crate::{DatabaseInitError, DbType, ensure_sqlite_db_file, parse_db_type};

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

impl StartupDatabaseConnection {
    pub fn establish(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        ids: &IdGenerator,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_with_preset(
            db_url,
            sqlite_busy_timeout,
            &PresetFxSeed {
                ids,
                now: &|| chrono::Utc::now().timestamp_millis(),
            },
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn establish_for_test(
        db_url: &str,
        sqlite_busy_timeout: Duration,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_for_test_at(db_url, sqlite_busy_timeout, 0)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn establish_for_test_at(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        effective_at: i64,
    ) -> Result<Self, DatabaseInitError> {
        Self::establish_with_preset(
            db_url,
            sqlite_busy_timeout,
            &PresetFxSeed {
                ids: crate::test_support::test_id_generator(),
                now: &|| effective_at,
            },
        )
    }

    fn establish_with_preset(
        db_url: &str,
        sqlite_busy_timeout: Duration,
        preset: &PresetFxSeed<'_>,
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                let migrated = initialize_postgres(&mut connection, preset, BootstrapFailure::None)
                    .map_err(|source| DatabaseInitError::Migration {
                        backend: "postgres",
                        source: source.to_string(),
                    })?;
                if migrated {
                    cyder_tools::log::info!("applied pending PostgreSQL migrations");
                }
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
                let migrated = initialize_sqlite(
                    &mut connection,
                    sqlite_busy_timeout,
                    preset,
                    BootstrapFailure::None,
                )
                .map_err(|source| DatabaseInitError::Migration {
                    backend: "sqlite",
                    source: source.to_string(),
                })?;
                // WAL changes the file header, so it follows successful admission.
                configure_sqlite_journal(&mut connection, &path)?;
                if migrated {
                    cyder_tools::log::info!("applied pending SQLite migrations");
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
}

fn configure_sqlite_journal(
    conn: &mut SqliteConnection,
    path: &Path,
) -> Result<(), DatabaseInitError> {
    conn.batch_execute("PRAGMA journal_mode=WAL;")
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.to_path_buf(),
            source: source.to_string(),
        })?;
    let journal = diesel::sql_query("SELECT journal_mode AS value FROM pragma_journal_mode")
        .get_result::<TextValue>(conn)
        .map_err(|source| DatabaseInitError::SqlitePragma {
            path: path.to_path_buf(),
            source: source.to_string(),
        })?;
    if !journal.value.eq_ignore_ascii_case("wal") && !path.as_os_str().eq(":memory:") {
        return Err(DatabaseInitError::SqlitePragma {
            path: path.to_path_buf(),
            source: "WAL journal mode was not applied".into(),
        });
    }
    Ok(())
}
