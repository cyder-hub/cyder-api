//! Install the base on an empty database and apply subsequent migrations in order.
use std::time::Duration;

use cyder_domain::{
    fx::{FxError, FxFactCandidate, FxRateFact},
    id::IdGenerator,
    system_setting::{SystemSetting, SystemSettingKey},
};
use diesel::{
    Connection as _, PgConnection, SqliteConnection,
    connection::{AnsiTransactionManager, TransactionManager},
    migration::{MigrationConnection, MigrationSource},
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use thiserror::Error;

mod catalog;
mod connection;
#[cfg(test)]
mod tests;

use connection::Connection;

const BASE_VERSION: &str = "20261106000000";
const DIAGNOSTIC_ACCOUNTING_VERSION: &str = "20261203000000";
const RETIRED_DIAGNOSTIC_SETTING: &str = "diagnostic.consumer_key_id";
const SQLITE_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/sqlite");
const POSTGRES_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/postgres");
const SETTINGS: [(SystemSettingKey, &str); 3] = [
    (SystemSettingKey::UserMaxKeysPerUser, "5"),
    (SystemSettingKey::UserDefaultGroupId, "null"),
    (SystemSettingKey::FxAutomaticEnabled, "true"),
];

type Result<T = ()> = std::result::Result<T, BootstrapError>;

#[derive(Debug, Error)]
pub(crate) enum BootstrapError {
    #[error("database operation failed: {0}")]
    Database(#[from] diesel::result::Error),
    #[error("migration failed: {0}")]
    Migration(#[from] Box<dyn std::error::Error + Send + Sync>),
    #[error("first installation requires an empty database (found an empty migration table)")]
    NoHistory,
    #[error("embedded migrations must start at the base and have unique versions")]
    Embedded,
    #[error("new installation requires an empty database namespace")]
    Nonempty,
    #[error("database migration history is not a prefix of the migrations in this binary")]
    Registration,
    #[error("database connection settings are incompatible with initialization")]
    ConnectionSettings,
    #[error("initialization requires its own outer transaction")]
    CallerTransaction,
    #[error("required business settings are missing or invalid")]
    Settings,
    #[error("could not create the initial FX fact: {0}")]
    PresetFx(#[from] FxError),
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
    AfterDiagnosticAccountingSchema,
    AfterPresetFx,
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

pub(crate) struct PresetFxSeed<'a> {
    pub ids: &'a IdGenerator,
    pub now: &'a dyn Fn() -> i64,
}

pub(crate) fn initialize_sqlite(
    conn: &mut SqliteConnection,
    busy_timeout: Duration,
    preset: &PresetFxSeed<'_>,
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
    let result = conn.immediate_transaction(|conn| {
        apply_migrations(
            conn,
            SQLITE_MIGRATIONS,
            |c| Connection::Sqlite(c),
            preset,
            fault,
        )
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
    preset: &PresetFxSeed<'_>,
    fault: BootstrapFailure,
) -> Result<bool> {
    if AnsiTransactionManager::transaction_manager_status_mut(conn)
        .transaction_depth()?
        .is_some()
    {
        return Err(BootstrapError::CallerTransaction);
    }
    conn.transaction(|conn| {
        Connection::Postgres(conn)
            .execute("SET LOCAL lock_timeout='10s'; SELECT pg_advisory_xact_lock(731702201,0);")?;
        apply_migrations(
            conn,
            POSTGRES_MIGRATIONS,
            |c| Connection::Postgres(c),
            preset,
            fault,
        )
    })
}

fn apply_migrations<C, DB>(
    conn: &mut C,
    source: impl MigrationSource<DB>,
    wrap: fn(&mut C) -> Connection<'_>,
    preset: &PresetFxSeed<'_>,
    fault: BootstrapFailure,
) -> Result<bool>
where
    DB: diesel::backend::Backend,
    C: MigrationConnection<Backend = DB> + MigrationHarness<DB>,
{
    let mut migrations = source.migrations()?;
    migrations.sort_by(|a, b| a.name().version().cmp(&b.name().version()));
    let versions: Vec<_> = migrations
        .iter()
        .map(|m| m.name().version().to_string())
        .collect();
    if versions.first().map(String::as_str) != Some(BASE_VERSION)
        || versions.windows(2).any(|pair| pair[0] == pair[1])
    {
        return Err(BootstrapError::Embedded);
    }

    let applied = catalog::applied_versions(&mut wrap(conn), versions.len() + 1)?;
    if !versions.starts_with(&applied) {
        return Err(BootstrapError::Registration);
    }
    if applied.is_empty() {
        conn.setup()?;
    } else if applied.len() < versions.len() {
        let prior_to_retirement = applied == [BASE_VERSION]
            && versions
                .iter()
                .any(|version| version == DIAGNOSTIC_ACCOUNTING_VERSION);
        validate_settings(&mut wrap(conn), prior_to_retirement)?;
    }
    for migration in &migrations[applied.len()..] {
        conn.run_migration(migration.as_ref())?;
        if migration.name().version() == BASE_VERSION.into() {
            fault.check(BootstrapFailure::AfterMigration)?;
            seed_settings(&mut wrap(conn))?;
            fault.check(BootstrapFailure::AfterSettings)?;
        } else if migration.name().version() == DIAGNOSTIC_ACCOUNTING_VERSION.into() {
            fault.check(BootstrapFailure::AfterDiagnosticAccountingSchema)?;
            let mut connection = wrap(conn);
            if connection.number("SELECT CAST(CASE WHEN EXISTS(SELECT 1 FROM fx_rate_fact) THEN 1 ELSE 0 END AS BIGINT) AS value")? == 0 {
                let effective_at = (preset.now)();
                connection.seed_preset_fx(&FxRateFact::try_new(
                    preset.ids.generate_id(),
                    FxFactCandidate::preset(),
                    effective_at,
                )?)?;
            }
            fault.check(BootstrapFailure::AfterPresetFx)?;
        }
    }
    validate_settings(&mut wrap(conn), false)?;
    fault.check(BootstrapFailure::BeforeCommit)?;
    #[cfg(any(test, feature = "test-support"))]
    if fault == BootstrapFailure::DeferredCommit {
        wrap(conn).execute("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'synthetic','Synthetic',0,0,0)")?;
    }
    Ok(applied.len() < versions.len())
}

fn seed_settings(conn: &mut Connection<'_>) -> Result<()> {
    let initialized_at = chrono::Utc::now().timestamp_millis();
    if initialized_at < 0 {
        return Err(BootstrapError::Settings);
    }
    for (key, value) in SETTINGS {
        conn.seed(key.as_str(), value, initialized_at)?;
    }
    Ok(())
}

fn validate_settings(conn: &mut Connection<'_>, prior_to_retirement: bool) -> Result<()> {
    let rows = conn.settings()?;
    if rows.len() != SETTINGS.len() + usize::from(prior_to_retirement) {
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
    if prior_to_retirement {
        let retired = rows
            .iter()
            .find(|row| row.setting_key == RETIRED_DIAGNOSTIC_SETTING)
            .ok_or(BootstrapError::Settings)?;
        let value = serde_json::from_str::<Option<i64>>(&retired.value_json)
            .map_err(|_| BootstrapError::Settings)?;
        if retired.revision < 0 || retired.updated_at < 0 || value.is_some_and(|id| id <= 0) {
            return Err(BootstrapError::Settings);
        }
    }
    Ok(())
}
