//! Ordered R10 database migrations.
//!
//! R10.1 is the base schema. R10.3, R10.2, the Rate Card root-binding fix, the
//! R10.6/R10.8 and R10.4/R10.7 channel increments, and the billing-profile
//! default repair are ordinary increments over that base. Startup accepts only
//! an empty registration or a contiguous prefix of this migration chain, then
//! applies every pending migration in one outer transaction.

use std::{error::Error, fmt};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

const R101_BASELINE_VERSION: &str = "20260916090000";
const R103_POLICY_VERSION: &str = "20260918090000";
pub(crate) const R102_INCREMENT_VERSION: &str = "20260919090000";
pub(crate) const RATE_CARD_ROOT_BINDING_VERSION: &str = "20260920090000";
pub(crate) const R106_R108_CHANNELS_VERSION: &str = "20260920100000";
pub(crate) const R104_R107_CHANNELS_VERSION: &str = "20260921090000";
pub(crate) const BILLING_PROFILE_DEFAULTS_VERSION: &str = "20260921100000";
pub(crate) const REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION: &str = "20260921110000";
pub(crate) const DIAGNOSTIC_SETTINGS_VERSION: &str = "20260922090000";
pub(crate) const REQUEST_DIAGNOSTIC_CONTEXT_VERSION: &str = "20260922100000";
pub(crate) const DIAGNOSTIC_TEMPLATE_V2_VERSION: &str = "20260923100000";
pub(crate) const R105_R109_CHANNELS_VERSION: &str = "20260923110000";
pub(crate) const PERIODIC_PRICING_VERSION: &str = "20260923120000";
pub(crate) const SQLITE_R102_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/sqlite_r102");
pub(crate) const POSTGRES_R102_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/postgres_r102");

const MARKER_NAME: &str = "__diesel_schema_migrations";

pub(crate) type MigrationBootstrapResult<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MigrationState {
    Empty,
    R101,
    R103,
    R102,
    RateCardRootBinding,
    R106R108Channels,
    R104R107Channels,
    BillingProfileDefaults,
    RequestChannelSnapshotInvariants,
    DiagnosticSettings,
    RequestDiagnosticContext,
    DiagnosticTemplateV2,
    R105R109Channels,
    Current,
}

#[derive(Debug)]
struct MigrationRegistrationError {
    backend: &'static str,
    versions: Vec<String>,
}

impl fmt::Display for MigrationRegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} database has an unknown or non-contiguous migration registration {:?}; expected an empty registration or a prefix of [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]",
            self.backend,
            self.versions,
            R101_BASELINE_VERSION,
            R103_POLICY_VERSION,
            R102_INCREMENT_VERSION,
            RATE_CARD_ROOT_BINDING_VERSION,
            R106_R108_CHANNELS_VERSION,
            R104_R107_CHANNELS_VERSION,
            BILLING_PROFILE_DEFAULTS_VERSION,
            REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION,
            DIAGNOSTIC_SETTINGS_VERSION,
            REQUEST_DIAGNOSTIC_CONTEXT_VERSION,
            DIAGNOSTIC_TEMPLATE_V2_VERSION,
            R105_R109_CHANNELS_VERSION,
            PERIODIC_PRICING_VERSION
        )
    }
}

impl Error for MigrationRegistrationError {}

fn classify_versions(
    backend: &'static str,
    versions: Vec<String>,
) -> MigrationBootstrapResult<MigrationState> {
    let state = match versions.as_slice() {
        [] => MigrationState::Empty,
        [r101] if r101 == R101_BASELINE_VERSION => MigrationState::R101,
        [r101, r103] if r101 == R101_BASELINE_VERSION && r103 == R103_POLICY_VERSION => {
            MigrationState::R103
        }
        [r101, r103, r102]
            if r101 == R101_BASELINE_VERSION
                && r103 == R103_POLICY_VERSION
                && r102 == R102_INCREMENT_VERSION =>
        {
            MigrationState::R102
        }
        [r101, r103, r102, binding]
            if r101 == R101_BASELINE_VERSION
                && r103 == R103_POLICY_VERSION
                && r102 == R102_INCREMENT_VERSION
                && binding == RATE_CARD_ROOT_BINDING_VERSION =>
        {
            MigrationState::RateCardRootBinding
        }
        [r101, r103, r102, binding, channels]
            if r101 == R101_BASELINE_VERSION
                && r103 == R103_POLICY_VERSION
                && r102 == R102_INCREMENT_VERSION
                && binding == RATE_CARD_ROOT_BINDING_VERSION
                && channels == R106_R108_CHANNELS_VERSION =>
        {
            MigrationState::R106R108Channels
        }
        [r101, r103, r102, binding, channels, r10407]
            if r101 == R101_BASELINE_VERSION
                && r103 == R103_POLICY_VERSION
                && r102 == R102_INCREMENT_VERSION
                && binding == RATE_CARD_ROOT_BINDING_VERSION
                && channels == R106_R108_CHANNELS_VERSION
                && r10407 == R104_R107_CHANNELS_VERSION =>
        {
            MigrationState::R104R107Channels
        }
        [
            r101,
            r103,
            r102,
            binding,
            channels,
            r10407,
            billing_defaults,
        ] if r101 == R101_BASELINE_VERSION
            && r103 == R103_POLICY_VERSION
            && r102 == R102_INCREMENT_VERSION
            && binding == RATE_CARD_ROOT_BINDING_VERSION
            && channels == R106_R108_CHANNELS_VERSION
            && r10407 == R104_R107_CHANNELS_VERSION
            && billing_defaults == BILLING_PROFILE_DEFAULTS_VERSION =>
        {
            MigrationState::BillingProfileDefaults
        }
        [
            r101,
            r103,
            r102,
            binding,
            channels,
            r10407,
            billing_defaults,
            snapshot_invariants,
        ] if r101 == R101_BASELINE_VERSION
            && r103 == R103_POLICY_VERSION
            && r102 == R102_INCREMENT_VERSION
            && binding == RATE_CARD_ROOT_BINDING_VERSION
            && channels == R106_R108_CHANNELS_VERSION
            && r10407 == R104_R107_CHANNELS_VERSION
            && billing_defaults == BILLING_PROFILE_DEFAULTS_VERSION
            && snapshot_invariants == REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION =>
        {
            MigrationState::RequestChannelSnapshotInvariants
        }
        [
            r101,
            r103,
            r102,
            binding,
            channels,
            r10407,
            billing_defaults,
            snapshot_invariants,
            diagnostic_settings,
        ] if r101 == R101_BASELINE_VERSION
            && r103 == R103_POLICY_VERSION
            && r102 == R102_INCREMENT_VERSION
            && binding == RATE_CARD_ROOT_BINDING_VERSION
            && channels == R106_R108_CHANNELS_VERSION
            && r10407 == R104_R107_CHANNELS_VERSION
            && billing_defaults == BILLING_PROFILE_DEFAULTS_VERSION
            && snapshot_invariants == REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION
            && diagnostic_settings == DIAGNOSTIC_SETTINGS_VERSION =>
        {
            MigrationState::DiagnosticSettings
        }
        [
            r101,
            r103,
            r102,
            binding,
            channels,
            r10407,
            billing_defaults,
            snapshot_invariants,
            diagnostic_settings,
            diagnostic_context,
        ] if r101 == R101_BASELINE_VERSION
            && r103 == R103_POLICY_VERSION
            && r102 == R102_INCREMENT_VERSION
            && binding == RATE_CARD_ROOT_BINDING_VERSION
            && channels == R106_R108_CHANNELS_VERSION
            && r10407 == R104_R107_CHANNELS_VERSION
            && billing_defaults == BILLING_PROFILE_DEFAULTS_VERSION
            && snapshot_invariants == REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION
            && diagnostic_settings == DIAGNOSTIC_SETTINGS_VERSION
            && diagnostic_context == REQUEST_DIAGNOSTIC_CONTEXT_VERSION =>
        {
            MigrationState::RequestDiagnosticContext
        }
        [prefix @ .., version]
            if prefix.len() == 10
                && version == DIAGNOSTIC_TEMPLATE_V2_VERSION
                && classify_versions(backend, prefix.to_vec())?
                    == MigrationState::RequestDiagnosticContext =>
        {
            MigrationState::DiagnosticTemplateV2
        }
        [prefix @ .., version]
            if prefix.len() == 11
                && version == R105_R109_CHANNELS_VERSION
                && classify_versions(backend, prefix.to_vec())?
                    == MigrationState::DiagnosticTemplateV2 =>
        {
            MigrationState::R105R109Channels
        }
        [prefix @ .., version]
            if prefix.len() == 12
                && version == PERIODIC_PRICING_VERSION
                && classify_versions(backend, prefix.to_vec())?
                    == MigrationState::R105R109Channels =>
        {
            MigrationState::Current
        }
        _ => {
            return Err(Box::new(MigrationRegistrationError { backend, versions }));
        }
    };
    Ok(state)
}

fn sqlite_registered_versions(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult<Vec<String>> {
    let marker_count = diesel::sql_query(format!(
        "SELECT COUNT(*) AS value FROM sqlite_master WHERE type = 'table' AND name = '{MARKER_NAME}'"
    ))
    .get_result::<CountRow>(connection)?
    .value;
    if marker_count == 0 {
        return Ok(Vec::new());
    }
    Ok(diesel::sql_query(format!(
        "SELECT version AS value FROM main.{MARKER_NAME} ORDER BY version"
    ))
    .load::<TextRow>(connection)?
    .into_iter()
    .map(|row| row.value)
    .collect())
}

fn postgres_registered_versions(
    connection: &mut PgConnection,
) -> MigrationBootstrapResult<Vec<String>> {
    let marker_count = diesel::sql_query(format!(
        "SELECT COUNT(*)::bigint AS value FROM pg_catalog.pg_class AS c JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace WHERE n.nspname = pg_catalog.current_schema() AND c.relname = '{MARKER_NAME}' AND c.relkind IN ('r', 'p')"
    ))
    .get_result::<CountRow>(connection)?
    .value;
    if marker_count == 0 {
        return Ok(Vec::new());
    }
    let schema =
        diesel::sql_query("SELECT pg_catalog.quote_ident(pg_catalog.current_schema()) AS value")
            .get_result::<TextRow>(connection)?
            .value;
    Ok(diesel::sql_query(format!(
        "SELECT version AS value FROM ONLY {schema}.{MARKER_NAME} ORDER BY version"
    ))
    .load::<TextRow>(connection)?
    .into_iter()
    .map(|row| row.value)
    .collect())
}

fn sqlite_migration_state(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult<MigrationState> {
    classify_versions("sqlite", sqlite_registered_versions(connection)?)
}

fn postgres_migration_state(
    connection: &mut PgConnection,
) -> MigrationBootstrapResult<MigrationState> {
    classify_versions("postgres", postgres_registered_versions(connection)?)
}

pub(crate) fn validate_sqlite_schema(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult {
    sqlite_migration_state(connection)?;
    Ok(())
}

pub(crate) fn run_sqlite_migrations(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    sqlite_migration_state(connection)?;
    connection.batch_execute("PRAGMA foreign_keys = OFF;")?;
    let result = connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        tx.run_pending_migrations(SQLITE_R102_MIGRATIONS)?;
        if sqlite_migration_state(tx)? != MigrationState::Current {
            return Err("SQLite migrations did not reach the current registration".into());
        }
        validate_sqlite_foreign_keys(tx)
    });
    let restore_foreign_keys = connection.batch_execute("PRAGMA foreign_keys = ON;");
    result?;
    restore_foreign_keys?;
    Ok(())
}

pub(crate) fn run_postgres_migrations(connection: &mut PgConnection) -> MigrationBootstrapResult {
    postgres_migration_state(connection)?;
    connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        tx.run_pending_migrations(POSTGRES_R102_MIGRATIONS)?;
        if postgres_migration_state(tx)? != MigrationState::Current {
            return Err("PostgreSQL migrations did not reach the current registration".into());
        }
        Ok(())
    })?;
    Ok(())
}

fn validate_sqlite_foreign_keys(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    let count = diesel::sql_query("SELECT count(*) AS value FROM pragma_foreign_key_check")
        .get_result::<CountRow>(connection)?;
    if count.value != 0 {
        return Err(std::io::Error::other("migration has inconsistent foreign keys").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_contiguous_r10_migration_prefixes_are_admitted() {
        for backend in ["sqlite", "postgres"] {
            assert_eq!(
                classify_versions(backend, vec![]).unwrap(),
                MigrationState::Empty
            );
            assert_eq!(
                classify_versions(backend, vec![R101_BASELINE_VERSION.into()]).unwrap(),
                MigrationState::R101
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![R101_BASELINE_VERSION.into(), R103_POLICY_VERSION.into()]
                )
                .unwrap(),
                MigrationState::R103
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::R102
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                        RATE_CARD_ROOT_BINDING_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::RateCardRootBinding
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                        RATE_CARD_ROOT_BINDING_VERSION.into(),
                        R106_R108_CHANNELS_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::R106R108Channels
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                        RATE_CARD_ROOT_BINDING_VERSION.into(),
                        R106_R108_CHANNELS_VERSION.into(),
                        R104_R107_CHANNELS_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::R104R107Channels
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                        RATE_CARD_ROOT_BINDING_VERSION.into(),
                        R106_R108_CHANNELS_VERSION.into(),
                        R104_R107_CHANNELS_VERSION.into(),
                        BILLING_PROFILE_DEFAULTS_VERSION.into(),
                        REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION.into(),
                        DIAGNOSTIC_SETTINGS_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::DiagnosticSettings
            );
            assert_eq!(
                classify_versions(
                    backend,
                    vec![
                        R101_BASELINE_VERSION.into(),
                        R103_POLICY_VERSION.into(),
                        R102_INCREMENT_VERSION.into(),
                        RATE_CARD_ROOT_BINDING_VERSION.into(),
                        R106_R108_CHANNELS_VERSION.into(),
                        R104_R107_CHANNELS_VERSION.into(),
                        BILLING_PROFILE_DEFAULTS_VERSION.into(),
                        REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION.into(),
                        DIAGNOSTIC_SETTINGS_VERSION.into(),
                        REQUEST_DIAGNOSTIC_CONTEXT_VERSION.into(),
                    ]
                )
                .unwrap(),
                MigrationState::RequestDiagnosticContext
            );
            assert_eq!(
                classify_versions(
                    backend,
                    [
                        R101_BASELINE_VERSION,
                        R103_POLICY_VERSION,
                        R102_INCREMENT_VERSION,
                        RATE_CARD_ROOT_BINDING_VERSION,
                        R106_R108_CHANNELS_VERSION,
                        R104_R107_CHANNELS_VERSION,
                        BILLING_PROFILE_DEFAULTS_VERSION,
                        REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION,
                        DIAGNOSTIC_SETTINGS_VERSION,
                        REQUEST_DIAGNOSTIC_CONTEXT_VERSION,
                        DIAGNOSTIC_TEMPLATE_V2_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::DiagnosticTemplateV2
            );
            assert_eq!(
                classify_versions(
                    backend,
                    [
                        R101_BASELINE_VERSION,
                        R103_POLICY_VERSION,
                        R102_INCREMENT_VERSION,
                        RATE_CARD_ROOT_BINDING_VERSION,
                        R106_R108_CHANNELS_VERSION,
                        R104_R107_CHANNELS_VERSION,
                        BILLING_PROFILE_DEFAULTS_VERSION,
                        REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION,
                        DIAGNOSTIC_SETTINGS_VERSION,
                        REQUEST_DIAGNOSTIC_CONTEXT_VERSION,
                        DIAGNOSTIC_TEMPLATE_V2_VERSION,
                        R105_R109_CHANNELS_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::R105R109Channels
            );
            assert_eq!(
                classify_versions(
                    backend,
                    [
                        R101_BASELINE_VERSION,
                        R103_POLICY_VERSION,
                        R102_INCREMENT_VERSION,
                        RATE_CARD_ROOT_BINDING_VERSION,
                        R106_R108_CHANNELS_VERSION,
                        R104_R107_CHANNELS_VERSION,
                        BILLING_PROFILE_DEFAULTS_VERSION,
                        REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION,
                        DIAGNOSTIC_SETTINGS_VERSION,
                        REQUEST_DIAGNOSTIC_CONTEXT_VERSION,
                        DIAGNOSTIC_TEMPLATE_V2_VERSION,
                        R105_R109_CHANNELS_VERSION,
                        PERIODIC_PRICING_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::Current
            );
            for invalid in [
                vec![R103_POLICY_VERSION.into()],
                vec![R101_BASELINE_VERSION.into(), R102_INCREMENT_VERSION.into()],
                vec![R101_BASELINE_VERSION.into(), "99999999999999".into()],
                vec![
                    R101_BASELINE_VERSION.into(),
                    R103_POLICY_VERSION.into(),
                    R102_INCREMENT_VERSION.into(),
                    RATE_CARD_ROOT_BINDING_VERSION.into(),
                    R104_R107_CHANNELS_VERSION.into(),
                ],
                vec![
                    R101_BASELINE_VERSION.into(),
                    R103_POLICY_VERSION.into(),
                    R102_INCREMENT_VERSION.into(),
                    RATE_CARD_ROOT_BINDING_VERSION.into(),
                    R106_R108_CHANNELS_VERSION.into(),
                    "99999999999999".into(),
                ],
            ] {
                assert!(classify_versions(backend, invalid).is_err());
            }
        }
    }
}
