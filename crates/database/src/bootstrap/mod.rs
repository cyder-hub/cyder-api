//! New installations only. Catalog admission precedes every Diesel setup call.
use std::time::Duration;

use cyder_domain::system_setting::{SystemSetting, SystemSettingKey};
use diesel::{
    Connection as _, PgConnection, SqliteConnection,
    connection::{AnsiTransactionManager, TransactionManager},
    migration::MigrationSource,
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use thiserror::Error;

mod catalog;
mod connection;
mod sql_tokens;

use catalog::State;
use connection::Connection;

const BASE_VERSION: &str = "20261106000000";
const SQLITE_BASE: EmbeddedMigrations = embed_migrations!("migrations/sqlite");
const POSTGRES_BASE: EmbeddedMigrations = embed_migrations!("migrations/postgres");
const SETTINGS: [(SystemSettingKey, &str); 4] = [
    (SystemSettingKey::UserMaxKeysPerUser, "5"),
    (SystemSettingKey::UserDefaultGroupId, "null"),
    (SystemSettingKey::FxAutomaticEnabled, "true"),
    (SystemSettingKey::DiagnosticConsumerKeyId, "null"),
];

type Result<T = ()> = std::result::Result<T, BootstrapError>;

#[derive(Debug, Error)]
pub(crate) enum BootstrapError {
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("base migration failed: {0}")]
    Migration(#[from] Box<dyn std::error::Error + Send + Sync>),
    #[error("database catalog does not match the new base: {0}")]
    Catalog(&'static str),
    #[error("new installation requires an empty database namespace")]
    Nonempty,
    #[error("database registration must be empty or contain only 20261106000000")]
    Registration,
    #[error("database connection settings are incompatible with initialization")]
    ConnectionSettings,
    #[error("initialization requires its own outer transaction")]
    CallerTransaction,
    #[error("the four required business settings are missing or invalid")]
    Settings,
    #[error("initialization failure injected for a test")]
    InjectedFailure,
    #[error("initialization rollback failed after {cause}: {source}")]
    Rollback {
        cause: Box<BootstrapError>,
        source: diesel::result::Error,
    },
}

/// Available through test support only; no configuration or CLI can enable it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(test, feature = "test-support")), allow(dead_code))]
pub enum BootstrapFailure {
    None,
    AfterMigration,
    AfterSettings,
    BeforeCommit,
    #[cfg(any(test, feature = "test-support"))]
    DeferredCommit,
}

impl BootstrapFailure {
    fn check(self, boundary: Self) -> Result<()> {
        if self == boundary {
            Err(BootstrapError::InjectedFailure)
        } else {
            Ok(())
        }
    }
}

pub(crate) fn initialize_sqlite(
    conn: &mut SqliteConnection,
    busy_timeout: Duration,
    fault: BootstrapFailure,
) -> Result<bool> {
    if AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err(BootstrapError::CallerTransaction);
    }
    // Connection-local pragmas cannot change an admitted or rejected file's header.
    let mut probe = Connection::Sqlite(conn);
    let timeout_ms = busy_timeout.as_millis().min(i32::MAX as u128);
    probe.execute(&format!(
        "PRAGMA busy_timeout={timeout_ms}; PRAGMA foreign_keys=ON;"
    ))?;
    if probe.number("SELECT foreign_keys AS value FROM pragma_foreign_keys")? != 1 {
        return Err(BootstrapError::ConnectionSettings);
    }
    // A consistent read snapshot prevents a concurrent initializer's commit
    // from appearing halfway through the pre-lock empty-namespace inspection.
    conn.transaction::<_, BootstrapError, _>(|conn| {
        catalog::inspect(&mut Connection::Sqlite(conn))
    })?;
    let result = conn.immediate_transaction(|conn| {
        if catalog::inspect(&mut Connection::Sqlite(conn))? == State::Installed {
            validate_settings(&mut Connection::Sqlite(conn))?;
            return Ok(false);
        }
        // applied_migrations creates Diesel's technical table. The locked,
        // read-only inspection above has already proved it safe to do so.
        if !conn.applied_migrations()?.is_empty() {
            return Err(BootstrapError::Registration);
        }
        let migrations =
            <EmbeddedMigrations as MigrationSource<diesel::sqlite::Sqlite>>::migrations(
                &SQLITE_BASE,
            )?;
        if migrations.len() != 1 || migrations[0].name().version().to_string() != BASE_VERSION {
            return Err(BootstrapError::Catalog("embedded migration"));
        }
        conn.run_migration(migrations[0].as_ref())?;
        finish_installation(&mut Connection::Sqlite(conn), fault)?;
        Ok(true)
    });
    if let Err(cause) = result {
        // SQLite leaves a transaction open after a deferred-FK COMMIT error.
        if AnsiTransactionManager::transaction_manager_status_mut(conn)
            .transaction_depth()
            .is_ok_and(|depth| depth.is_some())
        {
            if let Err(source) = AnsiTransactionManager::rollback_transaction(conn) {
                return Err(BootstrapError::Rollback {
                    cause: Box::new(cause),
                    source,
                });
            }
        }
        return Err(cause);
    }
    result
}

pub(crate) fn initialize_postgres(
    conn: &mut PgConnection,
    fault: BootstrapFailure,
) -> Result<bool> {
    if AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err(BootstrapError::CallerTransaction);
    }
    conn.build_transaction()
        .repeatable_read()
        .read_only()
        .run::<_, BootstrapError, _>(|conn| catalog::inspect(&mut Connection::Postgres(conn)))?;
    conn.transaction(|conn| {
        Connection::Postgres(conn)
            .execute("SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,0);")?;
        if catalog::inspect(&mut Connection::Postgres(conn))? == State::Installed {
            validate_settings(&mut Connection::Postgres(conn))?;
            return Ok(false);
        }
        if !conn.applied_migrations()?.is_empty() {
            return Err(BootstrapError::Registration);
        }
        let migrations =
            <EmbeddedMigrations as MigrationSource<diesel::pg::Pg>>::migrations(&POSTGRES_BASE)?;
        if migrations.len() != 1 || migrations[0].name().version().to_string() != BASE_VERSION {
            return Err(BootstrapError::Catalog("embedded migration"));
        }
        conn.run_migration(migrations[0].as_ref())?;
        finish_installation(&mut Connection::Postgres(conn), fault)?;
        Ok(true)
    })
}

fn finish_installation(conn: &mut Connection<'_>, fault: BootstrapFailure) -> Result<()> {
    fault.check(BootstrapFailure::AfterMigration)?;
    let initialized_at = chrono::Utc::now().timestamp_millis();
    if initialized_at < 0 {
        return Err(BootstrapError::Settings);
    }
    for (key, value) in SETTINGS {
        conn.seed(key.as_str(), value, initialized_at)?;
    }
    fault.check(BootstrapFailure::AfterSettings)?;
    if catalog::inspect(conn)? != State::Installed {
        return Err(BootstrapError::Registration);
    }
    validate_settings(conn)?;
    fault.check(BootstrapFailure::BeforeCommit)?;
    #[cfg(any(test, feature = "test-support"))]
    if fault == BootstrapFailure::DeferredCommit {
        conn.execute("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'synthetic','Synthetic',0,0,0)")?;
    }
    Ok(())
}

fn validate_settings(conn: &mut Connection<'_>) -> Result<()> {
    let rows = conn.settings()?;
    if rows.len() != SETTINGS.len() {
        return Err(BootstrapError::Settings);
    }
    for (key, _) in SETTINGS {
        let row = rows
            .iter()
            .find(|row| row.setting_key == key.as_str())
            .ok_or(BootstrapError::Settings)?;
        SystemSetting::decode(key, &row.value_json, row.revision, row.updated_at)
            .map_err(|_| BootstrapError::Settings)?;
    }
    Ok(())
}
