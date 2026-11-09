use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};

use crate::bootstrap::{BootstrapFailure, initialize_postgres, initialize_sqlite};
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
    ) -> Result<Self, DatabaseInitError> {
        match parse_db_type(db_url) {
            DbType::Postgres => {
                let mut connection = PgConnection::establish(db_url).map_err(|source| {
                    DatabaseInitError::PostgresConnection {
                        source: source.to_string(),
                    }
                })?;
                let initialized = initialize_postgres(&mut connection, BootstrapFailure::None)
                    .map_err(|source| DatabaseInitError::Migration {
                        backend: "postgres",
                        source: source.to_string(),
                    })?;
                if initialized {
                    cyder_tools::log::info!("initialized new PostgreSQL base database");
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
                let initialized =
                    initialize_sqlite(&mut connection, sqlite_busy_timeout, BootstrapFailure::None)
                        .map_err(|source| DatabaseInitError::Migration {
                            backend: "sqlite",
                            source: source.to_string(),
                        })?;
                // WAL changes the file header, so it follows successful admission.
                configure_sqlite_journal(&mut connection, &path)?;
                if initialized {
                    cyder_tools::log::info!("initialized new SQLite base database");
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
