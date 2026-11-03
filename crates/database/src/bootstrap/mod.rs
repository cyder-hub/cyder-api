//! Ordered R10 database migrations.
//!
//! R10.1 is the base schema. R10.3, R10.2, the Rate Card root-binding fix, the
//! R10.6/R10.8 and R10.4/R10.7 channel increments, and the billing-profile
//! default repair are ordinary increments over that base. Startup accepts only
//! an empty registration or a contiguous prefix of this migration chain, then
//! applies every pending migration in one outer transaction.

use std::{error::Error, fmt};

use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

pub(crate) mod current;
pub(crate) mod database_refactor_phase1;
pub(crate) mod database_refactor_phase2;
pub(crate) mod database_refactor_phase3;
pub(crate) mod facts_only;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod historical_fixture;
pub(crate) mod provider_go_command;
pub(crate) mod request_evidence_v24;
pub(crate) mod statistics_summary;
pub(crate) mod statistics_summary_state;
mod user_foundation;
pub(crate) mod user_login;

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
pub(crate) const HOME_USAGE_ACCOUNTING_VERSION: &str = "20260924120000";
pub(crate) const USD_AMOUNT_KIND_VERSION: &str = "20260924130000";
pub(crate) const STATISTICS_ROLLUPS_VERSION: &str = "20260924140000";
pub(crate) const USER_FOUNDATION_VERSION: &str = "20260926120000";
pub(crate) const USER_LOGIN_VERSION: &str = "20260928120000";
pub(crate) const USER_CONSOLE_PHASE2_VERSION: &str = "20260929120000";
pub(crate) const SENSITIVE_CONTENT_VERSION: &str = "20260930120000";
pub(crate) const USER_ROLES_VERSION: &str = "20261001120000";
pub(crate) const SELF_STATISTICS_VERSION: &str = "20261001130000";
pub(crate) const OPERATION_AUDIT_VERSION: &str = "20261002090000";
pub(crate) const OPERATIONS_STATISTICS_VERSION: &str = "20261003100000";
pub(crate) const OPERATIONS_NOTIFICATIONS_VERSION: &str = "20261004090000";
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
    PeriodicPricing,
    HomeUsageAccounting,
    UsdAmountKind,
    SourceCurrent,
    UserFoundation,
    UserLogin,
    UserConsole,
    SensitiveContent,
    UserRoles,
    SelfStatistics,
    OperationAudit,
    OperationsStatistics,
    OperationsNotifications,
    Summary,
    FactsOnly27,
    Source28,
    Source29,
    Current,
    Current31,
    Current32,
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
            "{} database has an unknown or non-contiguous migration registration ({} steps); expected an empty registration or a prefix of [{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]",
            self.backend,
            self.versions.len(),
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
            HOME_USAGE_ACCOUNTING_VERSION,
            USD_AMOUNT_KIND_VERSION,
            STATISTICS_ROLLUPS_VERSION,
            USER_FOUNDATION_VERSION,
            USER_LOGIN_VERSION,
            USER_CONSOLE_PHASE2_VERSION,
            SENSITIVE_CONTENT_VERSION,
            USER_ROLES_VERSION,
            SELF_STATISTICS_VERSION,
            OPERATION_AUDIT_VERSION,
            OPERATIONS_STATISTICS_VERSION,
            OPERATIONS_NOTIFICATIONS_VERSION,
            statistics_summary::VERSION,
            facts_only::VERSION,
            database_refactor_phase1::sqlite::VERSION,
            database_refactor_phase2::VERSION,
            database_refactor_phase3::VERSION,
            request_evidence_v24::VERSION,
            provider_go_command::VERSION
        )
    }
}

impl Error for MigrationRegistrationError {}

fn classify_versions(
    backend: &'static str,
    versions: Vec<String>,
) -> MigrationBootstrapResult<MigrationState> {
    const CHAIN: &[(&str, MigrationState)] = &[
        (R101_BASELINE_VERSION, MigrationState::R101),
        (R103_POLICY_VERSION, MigrationState::R103),
        (R102_INCREMENT_VERSION, MigrationState::R102),
        (
            RATE_CARD_ROOT_BINDING_VERSION,
            MigrationState::RateCardRootBinding,
        ),
        (R106_R108_CHANNELS_VERSION, MigrationState::R106R108Channels),
        (R104_R107_CHANNELS_VERSION, MigrationState::R104R107Channels),
        (
            BILLING_PROFILE_DEFAULTS_VERSION,
            MigrationState::BillingProfileDefaults,
        ),
        (
            REQUEST_CHANNEL_SNAPSHOT_INVARIANTS_VERSION,
            MigrationState::RequestChannelSnapshotInvariants,
        ),
        (
            DIAGNOSTIC_SETTINGS_VERSION,
            MigrationState::DiagnosticSettings,
        ),
        (
            REQUEST_DIAGNOSTIC_CONTEXT_VERSION,
            MigrationState::RequestDiagnosticContext,
        ),
        (
            DIAGNOSTIC_TEMPLATE_V2_VERSION,
            MigrationState::DiagnosticTemplateV2,
        ),
        (R105_R109_CHANNELS_VERSION, MigrationState::R105R109Channels),
        (PERIODIC_PRICING_VERSION, MigrationState::PeriodicPricing),
        (
            HOME_USAGE_ACCOUNTING_VERSION,
            MigrationState::HomeUsageAccounting,
        ),
        (USD_AMOUNT_KIND_VERSION, MigrationState::UsdAmountKind),
        (STATISTICS_ROLLUPS_VERSION, MigrationState::SourceCurrent),
        (USER_FOUNDATION_VERSION, MigrationState::UserFoundation),
        (USER_LOGIN_VERSION, MigrationState::UserLogin),
        (USER_CONSOLE_PHASE2_VERSION, MigrationState::UserConsole),
        (SENSITIVE_CONTENT_VERSION, MigrationState::SensitiveContent),
        (USER_ROLES_VERSION, MigrationState::UserRoles),
        (SELF_STATISTICS_VERSION, MigrationState::SelfStatistics),
        (OPERATION_AUDIT_VERSION, MigrationState::OperationAudit),
        (
            OPERATIONS_STATISTICS_VERSION,
            MigrationState::OperationsStatistics,
        ),
        (
            OPERATIONS_NOTIFICATIONS_VERSION,
            MigrationState::OperationsNotifications,
        ),
        (statistics_summary::VERSION, MigrationState::Summary),
        (facts_only::VERSION, MigrationState::FactsOnly27),
        (
            database_refactor_phase1::sqlite::VERSION,
            MigrationState::Source28,
        ),
        (database_refactor_phase2::VERSION, MigrationState::Source29),
        (database_refactor_phase3::VERSION, MigrationState::Current),
        (request_evidence_v24::VERSION, MigrationState::Current31),
        (provider_go_command::VERSION, MigrationState::Current32),
    ];
    if versions.len() > CHAIN.len()
        || versions
            .iter()
            .zip(CHAIN)
            .any(|(actual, (expected, _))| actual != expected)
    {
        return Err(Box::new(MigrationRegistrationError { backend, versions }));
    }
    Ok(versions
        .len()
        .checked_sub(1)
        .map_or(MigrationState::Empty, |index| CHAIN[index].1))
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
    require_supported_origin(sqlite_migration_state(connection)?)?;
    Ok(())
}

pub(crate) fn run_sqlite_migrations(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    run_sqlite_migrations_with_generator(connection, &IdGenerator::new(0))
}

fn require_supported_origin(state: MigrationState) -> MigrationBootstrapResult {
    if matches!(
        state,
        MigrationState::Empty
            | MigrationState::SourceCurrent
            | MigrationState::UserFoundation
            | MigrationState::UserLogin
            | MigrationState::UserConsole
            | MigrationState::SensitiveContent
            | MigrationState::UserRoles
            | MigrationState::SelfStatistics
            | MigrationState::OperationAudit
            | MigrationState::OperationsStatistics
            | MigrationState::OperationsNotifications
            | MigrationState::Summary
            | MigrationState::FactsOnly27
            | MigrationState::Source28
            | MigrationState::Source29
            | MigrationState::Current
            | MigrationState::Current31
            | MigrationState::Current32
    ) {
        Ok(())
    } else {
        Err(std::io::Error::other("Current migration requires an empty database or the exact 16-, 17-, 18-, 19-, 20-, 21-, 22-, 23-, 24-, 25-, 26-, 27-, 28-, 29-, 30-, 31-, or 32-step registration").into())
    }
}

pub(crate) fn run_sqlite_migrations_with_generator(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_sqlite_migrations_with_generator_and_currency(connection, generator, AccountCurrency::Usd)
}

pub(crate) fn run_sqlite_migrations_with_generator_and_currency(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    run_sqlite_migrations_to_target(connection, generator, currency, MigrationTarget::Current)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_sqlite_notifications_boundary_for_test(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_sqlite_migrations_to_target(
        connection,
        generator,
        AccountCurrency::Usd,
        MigrationTarget::Notifications,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MigrationTarget {
    Notifications,
    Summary,
    FactsOnly27,
    Current,
    #[cfg(any(test, feature = "test-support"))]
    Historical(MigrationState),
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_sqlite_facts_only27_boundary_for_test(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_sqlite_facts_only27_with_currency_for_test(connection, generator, AccountCurrency::Usd)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_sqlite_facts_only27_with_currency_for_test(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    run_sqlite_migrations_to_target(
        connection,
        generator,
        currency,
        MigrationTarget::FactsOnly27,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_postgres_facts_only27_boundary_for_test(
    connection: &mut PgConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_postgres_facts_only27_with_currency_for_test(connection, generator, AccountCurrency::Usd)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_postgres_facts_only27_with_currency_for_test(
    connection: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    run_postgres_migrations_to_target(
        connection,
        generator,
        currency,
        MigrationTarget::FactsOnly27,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_sqlite_summary_boundary_for_test(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_sqlite_migrations_to_target(
        connection,
        generator,
        AccountCurrency::Usd,
        MigrationTarget::Summary,
    )
}
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_postgres_summary_boundary_for_test(
    connection: &mut PgConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_postgres_migrations_to_target(
        connection,
        generator,
        AccountCurrency::Usd,
        MigrationTarget::Summary,
    )
}

fn run_sqlite_migrations_to_target(
    connection: &mut SqliteConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    target: MigrationTarget,
) -> MigrationBootstrapResult {
    if target == MigrationTarget::Current {
        return current::sqlite(connection, generator, currency);
    }
    let origin = sqlite_migration_state(connection)?;
    require_supported_origin(origin)?;
    if origin == MigrationState::SourceCurrent {
        user_foundation::preflight_sqlite(connection)?;
    }
    // Source migrations must retarget references when replacing USD tables.
    // The User migrations instead preserve references to their final names.
    connection.batch_execute("PRAGMA foreign_keys = OFF; PRAGMA legacy_alter_table = OFF;")?;
    let result = connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        let pending = tx.pending_migrations(SQLITE_R102_MIGRATIONS)?;
        for migration in &pending {
            if migration.name().version().to_string().as_str() < USER_FOUNDATION_VERSION {
                tx.run_migration(migration.as_ref())?;
            }
        }
        tx.batch_execute("PRAGMA legacy_alter_table = ON;")?;
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SourceCurrent)
            && sqlite_migration_state(tx)? == MigrationState::SourceCurrent
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::SourceCurrent {
            let keys = user_foundation::preflight_sqlite(tx)?;
            user_foundation::prepare_sqlite_map(tx, &keys, generator)?;
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_FOUNDATION_VERSION)
                .ok_or_else(|| std::io::Error::other("User migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
            user_foundation::audit_sqlite(tx, keys.len())?;
            tx.batch_execute("DROP TABLE user_foundation_map;")?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserFoundation)
            && sqlite_migration_state(tx)? == MigrationState::UserFoundation
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::UserFoundation {
            let manager_count = user_login::prepare_sqlite_parameters(
                tx,
                currency,
                chrono::Utc::now().timestamp_millis(),
                generator,
            )
            .map_err(std::io::Error::other)?;
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_LOGIN_VERSION)
                .ok_or_else(|| std::io::Error::other("User login migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
            user_login::finish_sqlite(tx, manager_count).map_err(std::io::Error::other)?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserLogin)
            && sqlite_migration_state(tx)? == MigrationState::UserLogin
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::UserLogin {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == USER_CONSOLE_PHASE2_VERSION
                })
                .ok_or_else(|| std::io::Error::other("User console migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserConsole)
            && sqlite_migration_state(tx)? == MigrationState::UserConsole
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::UserConsole {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == SENSITIVE_CONTENT_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Sensitive content migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SensitiveContent)
            && sqlite_migration_state(tx)? == MigrationState::SensitiveContent
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::SensitiveContent {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_ROLES_VERSION)
                .ok_or_else(|| std::io::Error::other("User roles migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserRoles)
            && sqlite_migration_state(tx)? == MigrationState::UserRoles
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::UserRoles {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == SELF_STATISTICS_VERSION)
                .ok_or_else(|| {
                    std::io::Error::other("Self statistics migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SelfStatistics)
            && sqlite_migration_state(tx)? == MigrationState::SelfStatistics
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::SelfStatistics {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == OPERATION_AUDIT_VERSION)
                .ok_or_else(|| {
                    std::io::Error::other("Operation audit migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationAudit)
            && sqlite_migration_state(tx)? == MigrationState::OperationAudit
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::OperationAudit {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == OPERATIONS_STATISTICS_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Operations statistics migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationsStatistics)
            && sqlite_migration_state(tx)? == MigrationState::OperationsStatistics
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if sqlite_migration_state(tx)? == MigrationState::OperationsStatistics {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == OPERATIONS_NOTIFICATIONS_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Operations notifications migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationsNotifications)
            && sqlite_migration_state(tx)? == MigrationState::OperationsNotifications
        {
            return validate_sqlite_foreign_keys(tx);
        }
        if target != MigrationTarget::Notifications
            && sqlite_migration_state(tx)? == MigrationState::OperationsNotifications
        {
            if target == MigrationTarget::Summary {
                // Frozen historical boundary alone needs initialized summaries.
                statistics_summary::apply_sqlite(tx, &Default::default())?;
            } else {
                // The same transaction drops these tables next; do not scan or
                // rebuild discarded derived rows during ordinary startup.
                let migration = pending
                    .iter()
                    .find(|m| m.name().version().to_string() == statistics_summary::VERSION)
                    .ok_or_else(|| {
                        std::io::Error::other("Historical summary migration asset is missing")
                    })?;
                tx.run_migration(migration.as_ref())?;
            }
        }
        if matches!(
            target,
            MigrationTarget::Current | MigrationTarget::FactsOnly27
        ) && sqlite_migration_state(tx)? == MigrationState::Summary
        {
            let migration = pending
                .iter()
                .find(|m| m.name().version().to_string() == facts_only::VERSION)
                .ok_or_else(|| std::io::Error::other("Facts-only migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        let expected = match target {
            MigrationTarget::Current => MigrationState::Current32,
            MigrationTarget::FactsOnly27 => MigrationState::FactsOnly27,
            MigrationTarget::Summary => MigrationState::Summary,
            MigrationTarget::Notifications => MigrationState::OperationsNotifications,
            #[cfg(any(test, feature = "test-support"))]
            MigrationTarget::Historical(state) => state,
        };
        if sqlite_migration_state(tx)? != expected {
            return Err("SQLite migrations did not reach the current registration".into());
        }
        if matches!(
            target,
            MigrationTarget::Current | MigrationTarget::FactsOnly27
        ) {
            facts_only::validate_sqlite(tx)?;
        }
        validate_sqlite_foreign_keys(tx)
    });
    let restore_foreign_keys =
        connection.batch_execute("PRAGMA legacy_alter_table = OFF; PRAGMA foreign_keys = ON;");
    result?;
    restore_foreign_keys?;
    Ok(())
}

pub(crate) fn run_postgres_migrations(connection: &mut PgConnection) -> MigrationBootstrapResult {
    run_postgres_migrations_with_generator(connection, &IdGenerator::new(0))
}

pub(crate) fn run_postgres_migrations_with_generator(
    connection: &mut PgConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_postgres_migrations_with_generator_and_currency(connection, generator, AccountCurrency::Usd)
}

pub(crate) fn run_postgres_migrations_with_generator_and_currency(
    connection: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
) -> MigrationBootstrapResult {
    run_postgres_migrations_to_target(connection, generator, currency, MigrationTarget::Current)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn run_postgres_notifications_boundary_for_test(
    connection: &mut PgConnection,
    generator: &IdGenerator,
) -> MigrationBootstrapResult {
    run_postgres_migrations_to_target(
        connection,
        generator,
        AccountCurrency::Usd,
        MigrationTarget::Notifications,
    )
}

fn run_postgres_migrations_to_target(
    connection: &mut PgConnection,
    generator: &IdGenerator,
    currency: AccountCurrency,
    target: MigrationTarget,
) -> MigrationBootstrapResult {
    if target == MigrationTarget::Current {
        return current::postgres(connection, generator, currency);
    }
    let origin = postgres_migration_state(connection)?;
    require_supported_origin(origin)?;
    if origin == MigrationState::SourceCurrent {
        user_foundation::preflight_postgres(connection)?;
    }
    connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        let pending = tx.pending_migrations(POSTGRES_R102_MIGRATIONS)?;
        for migration in &pending {
            if migration.name().version().to_string().as_str() < USER_FOUNDATION_VERSION {
                tx.run_migration(migration.as_ref())?;
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SourceCurrent)
            && postgres_migration_state(tx)? == MigrationState::SourceCurrent
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::SourceCurrent {
            let keys = user_foundation::preflight_postgres(tx)?;
            user_foundation::prepare_postgres_map(tx, &keys, generator)?;
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_FOUNDATION_VERSION)
                .ok_or_else(|| std::io::Error::other("User migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
            user_foundation::audit_postgres(tx, keys.len())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserFoundation)
            && postgres_migration_state(tx)? == MigrationState::UserFoundation
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::UserFoundation {
            let manager_count = user_login::prepare_postgres_parameters(
                tx,
                currency,
                chrono::Utc::now().timestamp_millis(),
                generator,
            )
            .map_err(std::io::Error::other)?;
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_LOGIN_VERSION)
                .ok_or_else(|| std::io::Error::other("User login migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
            user_login::finish_postgres(tx, manager_count).map_err(std::io::Error::other)?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserLogin)
            && postgres_migration_state(tx)? == MigrationState::UserLogin
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::UserLogin {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == USER_CONSOLE_PHASE2_VERSION
                })
                .ok_or_else(|| std::io::Error::other("User console migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserConsole)
            && postgres_migration_state(tx)? == MigrationState::UserConsole
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::UserConsole {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == SENSITIVE_CONTENT_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Sensitive content migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SensitiveContent)
            && postgres_migration_state(tx)? == MigrationState::SensitiveContent
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::SensitiveContent {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == USER_ROLES_VERSION)
                .ok_or_else(|| std::io::Error::other("User roles migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::UserRoles)
            && postgres_migration_state(tx)? == MigrationState::UserRoles
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::UserRoles {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == SELF_STATISTICS_VERSION)
                .ok_or_else(|| {
                    std::io::Error::other("Self statistics migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::SelfStatistics)
            && postgres_migration_state(tx)? == MigrationState::SelfStatistics
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::SelfStatistics {
            let migration = pending
                .iter()
                .find(|migration| migration.name().version().to_string() == OPERATION_AUDIT_VERSION)
                .ok_or_else(|| {
                    std::io::Error::other("Operation audit migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationAudit)
            && postgres_migration_state(tx)? == MigrationState::OperationAudit
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::OperationAudit {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == OPERATIONS_STATISTICS_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Operations statistics migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationsStatistics)
            && postgres_migration_state(tx)? == MigrationState::OperationsStatistics
        {
            return Ok(());
        }
        if postgres_migration_state(tx)? == MigrationState::OperationsStatistics {
            let migration = pending
                .iter()
                .find(|migration| {
                    migration.name().version().to_string() == OPERATIONS_NOTIFICATIONS_VERSION
                })
                .ok_or_else(|| {
                    std::io::Error::other("Operations notifications migration asset is missing")
                })?;
            tx.run_migration(migration.as_ref())?;
        }
        #[cfg(any(test, feature = "test-support"))]
        if target == MigrationTarget::Historical(MigrationState::OperationsNotifications)
            && postgres_migration_state(tx)? == MigrationState::OperationsNotifications
        {
            return Ok(());
        }
        if target != MigrationTarget::Notifications
            && postgres_migration_state(tx)? == MigrationState::OperationsNotifications
        {
            if target == MigrationTarget::Summary {
                // Frozen historical boundary alone needs initialized summaries.
                statistics_summary::apply_postgres(tx, &Default::default())?;
            } else {
                // The same transaction drops these tables next; do not scan or
                // rebuild discarded derived rows during ordinary startup.
                let migration = pending
                    .iter()
                    .find(|m| m.name().version().to_string() == statistics_summary::VERSION)
                    .ok_or_else(|| {
                        std::io::Error::other("Historical summary migration asset is missing")
                    })?;
                tx.run_migration(migration.as_ref())?;
            }
        }
        if matches!(
            target,
            MigrationTarget::Current | MigrationTarget::FactsOnly27
        ) && postgres_migration_state(tx)? == MigrationState::Summary
        {
            let migration = pending
                .iter()
                .find(|m| m.name().version().to_string() == facts_only::VERSION)
                .ok_or_else(|| std::io::Error::other("Facts-only migration asset is missing"))?;
            tx.run_migration(migration.as_ref())?;
        }
        let expected = match target {
            MigrationTarget::Current => MigrationState::Current32,
            MigrationTarget::FactsOnly27 => MigrationState::FactsOnly27,
            MigrationTarget::Summary => MigrationState::Summary,
            MigrationTarget::Notifications => MigrationState::OperationsNotifications,
            #[cfg(any(test, feature = "test-support"))]
            MigrationTarget::Historical(state) => state,
        };
        if postgres_migration_state(tx)? != expected {
            return Err("PostgreSQL migrations did not reach the current registration".into());
        }
        if matches!(
            target,
            MigrationTarget::Current | MigrationTarget::FactsOnly27
        ) {
            facts_only::validate_postgres(tx)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Keeps source-contract fixtures independent of the new production startup
/// chain while the retired Key runtime tests are replaced.
pub(crate) fn run_sqlite_source_migrations_for_test(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult {
    if sqlite_registered_versions(connection)?
        .iter()
        .any(|version| version >= &USER_FOUNDATION_VERSION.to_owned())
    {
        return Err("source-only migration runner refuses User Schema".into());
    }
    connection.batch_execute("PRAGMA foreign_keys = OFF;")?;
    let result = connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        let pending = tx.pending_migrations(SQLITE_R102_MIGRATIONS)?;
        for migration in &pending {
            if migration.name().version().to_string().as_str() < USER_FOUNDATION_VERSION {
                tx.run_migration(migration.as_ref())?;
            }
        }
        validate_sqlite_foreign_keys(tx)
    });
    let restore = connection.batch_execute("PRAGMA foreign_keys = ON;");
    result?;
    restore?;
    Ok(())
}

pub(crate) fn run_postgres_source_migrations_for_test(
    connection: &mut PgConnection,
) -> MigrationBootstrapResult {
    if postgres_registered_versions(connection)?
        .iter()
        .any(|version| version >= &USER_FOUNDATION_VERSION.to_owned())
    {
        return Err("source-only migration runner refuses User Schema".into());
    }
    connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        let pending = tx.pending_migrations(POSTGRES_R102_MIGRATIONS)?;
        for migration in &pending {
            if migration.name().version().to_string().as_str() < USER_FOUNDATION_VERSION {
                tx.run_migration(migration.as_ref())?;
            }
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
                MigrationState::PeriodicPricing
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
                        HOME_USAGE_ACCOUNTING_VERSION,
                        USD_AMOUNT_KIND_VERSION,
                        STATISTICS_ROLLUPS_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::SourceCurrent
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
                        HOME_USAGE_ACCOUNTING_VERSION,
                        USD_AMOUNT_KIND_VERSION,
                        STATISTICS_ROLLUPS_VERSION,
                        USER_FOUNDATION_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::UserFoundation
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
                        HOME_USAGE_ACCOUNTING_VERSION,
                        USD_AMOUNT_KIND_VERSION,
                        STATISTICS_ROLLUPS_VERSION,
                        USER_FOUNDATION_VERSION,
                        USER_LOGIN_VERSION,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
                )
                .unwrap(),
                MigrationState::UserLogin
            );
            let current = [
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
                HOME_USAGE_ACCOUNTING_VERSION,
                USD_AMOUNT_KIND_VERSION,
                STATISTICS_ROLLUPS_VERSION,
                USER_FOUNDATION_VERSION,
                USER_LOGIN_VERSION,
                USER_CONSOLE_PHASE2_VERSION,
                SENSITIVE_CONTENT_VERSION,
                USER_ROLES_VERSION,
                SELF_STATISTICS_VERSION,
                OPERATION_AUDIT_VERSION,
                OPERATIONS_STATISTICS_VERSION,
                OPERATIONS_NOTIFICATIONS_VERSION,
                statistics_summary::VERSION,
                facts_only::VERSION,
            ];
            assert_eq!(
                classify_versions(
                    backend,
                    current[..20]
                        .iter()
                        .map(|version| (*version).to_owned())
                        .collect()
                )
                .unwrap(),
                MigrationState::SensitiveContent
            );
            assert_eq!(
                classify_versions(
                    backend,
                    current[..21]
                        .iter()
                        .map(|version| (*version).to_owned())
                        .collect()
                )
                .unwrap(),
                MigrationState::UserRoles
            );
            assert_eq!(
                classify_versions(
                    backend,
                    current[..22]
                        .iter()
                        .map(|version| (*version).to_owned())
                        .collect()
                )
                .unwrap(),
                MigrationState::SelfStatistics
            );
            assert_eq!(
                classify_versions(
                    backend,
                    current[..25].iter().map(|v| (*v).to_owned()).collect()
                )
                .unwrap(),
                MigrationState::OperationsNotifications
            );
            assert_eq!(
                classify_versions(backend, current.into_iter().map(str::to_owned).collect())
                    .unwrap(),
                MigrationState::FactsOnly27
            );
            let mut registered28 = current.into_iter().map(str::to_owned).collect::<Vec<_>>();
            registered28.push(database_refactor_phase1::sqlite::VERSION.to_string());
            assert_eq!(
                classify_versions(backend, registered28.clone()).unwrap(),
                MigrationState::Source28
            );
            registered28.push(database_refactor_phase2::VERSION.to_string());
            assert_eq!(
                classify_versions(backend, registered28.clone()).unwrap(),
                MigrationState::Source29
            );
            registered28.push(database_refactor_phase3::VERSION.to_string());
            assert_eq!(
                classify_versions(backend, registered28.clone()).unwrap(),
                MigrationState::Current
            );
            for count in 0..=30 {
                let state = classify_versions(backend, registered28[..count].to_vec()).unwrap();
                assert_eq!(
                    require_supported_origin(state).is_ok(),
                    count == 0 || count >= 16
                );
            }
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

#[cfg(test)]
mod facts_only_upgrade_tests;
