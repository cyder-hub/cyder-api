//! Exact ordered Channel schema admission before migration bookkeeping or
//! persistent pragmas. Complete historical inputs upgrade transactionally.

use std::{error::Error, fmt};

use diesel::{PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod legacy_upgrade;

pub(crate) const CHANNEL_BASELINE_VERSION: &str = "20260916090000";
pub(crate) const CHANNEL_POLICY_VERSION: &str = "20260918090000";
pub(crate) const SQLITE_CHANNEL_POLICY_UP: &str =
    include_str!("../../migrations/sqlite_channel/2026-09-18-090000_r103_channel_policy/up.sql");
pub(crate) const POSTGRES_CHANNEL_POLICY_UP: &str =
    include_str!("../../migrations/postgres_channel/2026-09-18-090000_r103_channel_policy/up.sql");
pub(crate) const SQLITE_CHANNEL_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/sqlite_channel");
pub(crate) const POSTGRES_CHANNEL_MIGRATIONS: EmbeddedMigrations =
    embed_migrations!("migrations/postgres_channel");

const SQLITE_CATALOG: &str = include_str!("sqlite_catalog.sql");
const POSTGRES_CATALOG: &str = include_str!("postgres_catalog.sql");
const MARKER_NAME: &str = "__diesel_schema_migrations";
const MAX_SCHEMA_OBJECTS: usize = 2048;
const MAX_DEFINITION_BYTES: usize = 65_536;
const MAX_CATALOG_BYTES: usize = 1_048_576;

pub(crate) type MigrationBootstrapResult<T = ()> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(QueryableByName, Serialize)]
struct SchemaObject {
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    definition: String,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogFingerprints {
    catalog_format_version: u32,
    empty_sha256: String,
    marker_sha256: String,
    current_sha256: String,
    channel_baseline_sha256: String,
    legacy: Vec<LegacyFingerprint>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyFingerprint {
    versions: Vec<String>,
    sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemaState {
    Empty,
    Current,
    ChannelBaseline,
    LegacyComplete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SchemaRejection {
    UnknownOrPartial,
    LegacyMigrationRequired,
    CatalogTooLarge,
    InvalidBuildManifest,
}

#[derive(Debug)]
struct SchemaAdmissionError {
    backend: &'static str,
    reason: SchemaRejection,
}

impl fmt::Display for SchemaAdmissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let explanation = match self.reason {
            SchemaRejection::UnknownOrPartial => {
                "contains an unknown or partial schema/registration; R10.3 requires an empty target, the exact R10.1 channel baseline, or the complete current migration chain"
            }
            SchemaRejection::LegacyMigrationRequired => {
                "uses an incomplete retired migration chain; R10.3 only upgrades the exact complete R9.9 terminal schema"
            }
            SchemaRejection::CatalogTooLarge => {
                "schema catalog exceeds the bounded admission budget"
            }
            SchemaRejection::InvalidBuildManifest => "channel schema admission manifest is invalid",
        };
        write!(f, "{} database {explanation}", self.backend)
    }
}

impl Error for SchemaAdmissionError {}

fn rejected(backend: &'static str, reason: SchemaRejection) -> Box<dyn Error + Send + Sync> {
    Box::new(SchemaAdmissionError { backend, reason })
}

fn fingerprints(backend: &'static str) -> MigrationBootstrapResult<CatalogFingerprints> {
    let json = match backend {
        "sqlite" => include_str!("sqlite_fingerprints.json"),
        "postgres" => include_str!("postgres_fingerprints.json"),
        _ => return Err(rejected(backend, SchemaRejection::InvalidBuildManifest)),
    };
    let expected: CatalogFingerprints = serde_json::from_str(json)
        .map_err(|_| rejected(backend, SchemaRejection::InvalidBuildManifest))?;
    let valid_digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    if expected.catalog_format_version != 2
        || !valid_digest(&expected.empty_sha256)
        || !valid_digest(&expected.marker_sha256)
        || !valid_digest(&expected.current_sha256)
        || !valid_digest(&expected.channel_baseline_sha256)
        || expected.legacy.len() != 5
        || expected
            .legacy
            .iter()
            .any(|legacy| !valid_digest(&legacy.sha256))
    {
        return Err(rejected(backend, SchemaRejection::InvalidBuildManifest));
    }
    Ok(expected)
}

fn catalog_digest(
    backend: &'static str,
    objects: &mut [SchemaObject],
) -> MigrationBootstrapResult<String> {
    let mut bytes = 0_usize;
    if objects.len() > MAX_SCHEMA_OBJECTS {
        return Err(rejected(backend, SchemaRejection::CatalogTooLarge));
    }
    for object in objects.iter_mut() {
        if object.definition.len() > MAX_DEFINITION_BYTES {
            return Err(rejected(backend, SchemaRejection::CatalogTooLarge));
        }
        bytes = bytes
            .checked_add(object.kind.len())
            .and_then(|bytes| bytes.checked_add(object.name.len()))
            .and_then(|bytes| bytes.checked_add(object.definition.len()))
            .ok_or_else(|| rejected(backend, SchemaRejection::CatalogTooLarge))?;
        // Diesel's marker DDL and explicit maintenance fixtures differ only
        // in whitespace. Do not normalize application DDL or function bodies.
        if backend == "sqlite" && object.kind == "table" && object.name == MARKER_NAME {
            object
                .definition
                .retain(|character| !character.is_whitespace());
        }
    }
    if bytes > MAX_CATALOG_BYTES {
        return Err(rejected(backend, SchemaRejection::CatalogTooLarge));
    }
    objects
        .sort_unstable_by(|left, right| (&left.kind, &left.name).cmp(&(&right.kind, &right.name)));
    #[derive(Serialize)]
    struct CatalogMaterial<'a> {
        format_version: u32,
        objects: &'a [SchemaObject],
    }
    let material = serde_json::to_vec(&CatalogMaterial {
        format_version: 1,
        objects,
    })?;
    Ok(format!("{:x}", Sha256::digest(material)))
}

fn recognize_catalog(backend: &'static str, digest: &str) -> MigrationBootstrapResult {
    let expected = fingerprints(backend)?;
    if digest == expected.empty_sha256
        || digest == expected.marker_sha256
        || digest == expected.current_sha256
        || digest == expected.channel_baseline_sha256
        || expected.legacy.iter().any(|legacy| digest == legacy.sha256)
    {
        Ok(())
    } else {
        Err(rejected(backend, SchemaRejection::UnknownOrPartial))
    }
}

fn classify_schema(
    backend: &'static str,
    digest: &str,
    versions: &[String],
) -> MigrationBootstrapResult<SchemaState> {
    let expected = fingerprints(backend)?;
    if versions.is_empty() && (digest == expected.empty_sha256 || digest == expected.marker_sha256)
    {
        return Ok(SchemaState::Empty);
    }
    if digest == expected.current_sha256
        && versions == [CHANNEL_BASELINE_VERSION, CHANNEL_POLICY_VERSION]
    {
        return Ok(SchemaState::Current);
    }
    if digest == expected.channel_baseline_sha256 && versions == [CHANNEL_BASELINE_VERSION] {
        return Ok(SchemaState::ChannelBaseline);
    }
    if expected
        .legacy
        .iter()
        .any(|legacy| digest == legacy.sha256 && versions == legacy.versions)
    {
        return if versions == TERMINAL_LEGACY_VERSIONS {
            Ok(SchemaState::LegacyComplete)
        } else {
            Err(rejected(backend, SchemaRejection::LegacyMigrationRequired))
        };
    }
    Err(rejected(backend, SchemaRejection::UnknownOrPartial))
}

fn inspect_sqlite_schema(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult<(String, Vec<String>)> {
    let mut objects = diesel::sql_query(SQLITE_CATALOG).load::<SchemaObject>(connection)?;
    let marker = objects
        .iter()
        .any(|object| object.kind == "table" && object.name == MARKER_NAME);
    let digest = catalog_digest("sqlite", &mut objects)?;
    // Validate the whole catalog, including the marker's columns/PK/defaults
    // and attached triggers, before SELECTing any registration rows.
    recognize_catalog("sqlite", &digest)?;
    let versions = if marker {
        diesel::sql_query(
            "SELECT version AS value FROM main.__diesel_schema_migrations ORDER BY version",
        )
        .load::<TextRow>(connection)?
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Ok((digest, versions))
}

fn inspect_postgres_schema(
    connection: &mut PgConnection,
) -> MigrationBootstrapResult<(String, Vec<String>)> {
    let mut objects = diesel::sql_query(POSTGRES_CATALOG).load::<SchemaObject>(connection)?;
    let marker = objects
        .iter()
        .any(|object| object.kind == "relation" && object.name == MARKER_NAME);
    let digest = catalog_digest("postgres", &mut objects)?;
    // Unknown rules, RLS policies/functions and disabled FK triggers must be
    // rejected before reading a possibly attacker-modified marker relation.
    recognize_catalog("postgres", &digest)?;
    let versions = if marker {
        let schema = diesel::sql_query(
            "SELECT pg_catalog.quote_ident(pg_catalog.current_schema()) AS value",
        )
        .get_result::<TextRow>(connection)?
        .value;
        diesel::sql_query(format!(
            "SELECT version AS value FROM ONLY {schema}.__diesel_schema_migrations ORDER BY version"
        ))
        .load::<TextRow>(connection)?
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    Ok((digest, versions))
}

fn sqlite_schema_state(connection: &mut SqliteConnection) -> MigrationBootstrapResult<SchemaState> {
    let (digest, versions) = inspect_sqlite_schema(connection)?;
    classify_schema("sqlite", &digest, &versions)
}

fn postgres_schema_state(connection: &mut PgConnection) -> MigrationBootstrapResult<SchemaState> {
    let (digest, versions) = inspect_postgres_schema(connection)?;
    classify_schema("postgres", &digest, &versions)
}

// Only the exact terminal retired schema can be upgraded in place. Earlier
// prefixes stay rejected because their partial shape has no supported path.
const TERMINAL_LEGACY_VERSIONS: [&str; 5] = [
    "20260907090000",
    "20260911090000",
    "20260915090000",
    "20260915100000",
    "20260915120000",
];

pub(crate) fn validate_sqlite_schema(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult {
    sqlite_schema_state(connection)?;
    Ok(())
}

pub(crate) fn run_sqlite_migrations(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    match sqlite_schema_state(connection)? {
        SchemaState::Empty | SchemaState::ChannelBaseline => {
            run_sqlite_channel_increment(connection)?;
        }
        SchemaState::Current => {}
        SchemaState::LegacyComplete => {
            legacy_upgrade::sqlite(connection)?;
        }
    };
    if sqlite_schema_state(connection)? != SchemaState::Current {
        return Err(rejected("sqlite", SchemaRejection::UnknownOrPartial));
    }
    Ok(())
}

pub(crate) fn run_postgres_migrations(connection: &mut PgConnection) -> MigrationBootstrapResult {
    use diesel::Connection;
    match postgres_schema_state(connection)? {
        SchemaState::Empty | SchemaState::ChannelBaseline => {
            connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
                tx.run_pending_migrations(POSTGRES_CHANNEL_MIGRATIONS)?;
                if postgres_schema_state(tx)? != SchemaState::Current {
                    return Err(rejected("postgres", SchemaRejection::UnknownOrPartial));
                }
                Ok(())
            })?;
        }
        SchemaState::Current => {}
        SchemaState::LegacyComplete => {
            legacy_upgrade::postgres(connection)?;
        }
    };
    if postgres_schema_state(connection)? != SchemaState::Current {
        return Err(rejected("postgres", SchemaRejection::UnknownOrPartial));
    }
    Ok(())
}

fn run_sqlite_channel_increment(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    use diesel::{Connection, connection::SimpleConnection};
    // Catalog admission already completed. Rebuild and marker registration are
    // inside one owned transaction; restore FK mode on either outcome.
    connection.batch_execute("PRAGMA foreign_keys = OFF;")?;
    let result = connection.transaction::<_, Box<dyn Error + Send + Sync>, _>(|tx| {
        tx.run_pending_migrations(SQLITE_CHANNEL_MIGRATIONS)?;
        validate_sqlite_foreign_keys(tx)?;
        if sqlite_schema_state(tx)? != SchemaState::Current {
            return Err(rejected("sqlite", SchemaRejection::UnknownOrPartial));
        }
        Ok(())
    });
    let restore = connection.batch_execute("PRAGMA foreign_keys = ON;");
    result?;
    restore?;
    Ok(())
}

pub(super) fn validate_sqlite_foreign_keys(
    connection: &mut SqliteConnection,
) -> MigrationBootstrapResult {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        value: i64,
    }
    let count = diesel::sql_query("SELECT count(*) AS value FROM pragma_foreign_key_check")
        .get_result::<Count>(connection)?;
    if count.value != 0 {
        return Err(
            std::io::Error::other("Channel migration has inconsistent foreign keys").into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_digest_uses_independent_sorted_utf8_golden() {
        let mut objects = [
            SchemaObject {
                kind: "table".into(),
                name: "example".into(),
                definition: "CREATE TABLE example (id INTEGER, label TEXT DEFAULT '你好')".into(),
            },
            SchemaObject {
                kind: "index".into(),
                name: "example_index".into(),
                definition: "CREATE INDEX example_index ON example (id)".into(),
            },
        ];
        // Independently declared Node JSON/UTF-8/SHA-256, not a Rust-produced expectation.
        assert_eq!(
            catalog_digest("sqlite", &mut objects).unwrap(),
            "3a81e1dd4aeb4c7973690a51d2d13f5e50e0e1dabf2f888b209efd30ff2fd17d"
        );
        assert_eq!(objects[0].kind, "index");
    }

    #[test]
    fn only_exact_current_and_complete_terminal_legacy_registrations_are_admitted() {
        for backend in ["sqlite", "postgres"] {
            let manifest = fingerprints(backend).unwrap();
            assert_eq!(
                classify_schema(backend, &manifest.empty_sha256, &[]).unwrap(),
                SchemaState::Empty
            );
            assert_eq!(
                classify_schema(backend, &manifest.marker_sha256, &[]).unwrap(),
                SchemaState::Empty
            );
            assert_eq!(
                classify_schema(
                    backend,
                    &manifest.current_sha256,
                    &[
                        CHANNEL_BASELINE_VERSION.into(),
                        CHANNEL_POLICY_VERSION.into()
                    ]
                )
                .unwrap(),
                SchemaState::Current
            );
            assert!(classify_schema(backend, &manifest.current_sha256, &[]).is_err());
            assert_eq!(
                classify_schema(
                    backend,
                    &manifest.channel_baseline_sha256,
                    &[CHANNEL_BASELINE_VERSION.into()]
                )
                .unwrap(),
                SchemaState::ChannelBaseline
            );
            assert!(
                classify_schema(
                    backend,
                    &manifest.current_sha256,
                    &[CHANNEL_BASELINE_VERSION.into()]
                )
                .is_err()
            );
            assert!(
                classify_schema(
                    backend,
                    &manifest.channel_baseline_sha256,
                    &[
                        CHANNEL_BASELINE_VERSION.into(),
                        CHANNEL_POLICY_VERSION.into()
                    ]
                )
                .is_err()
            );
            for legacy in manifest.legacy {
                if legacy.versions == TERMINAL_LEGACY_VERSIONS {
                    assert_eq!(
                        classify_schema(backend, &legacy.sha256, &legacy.versions).unwrap(),
                        SchemaState::LegacyComplete
                    );
                } else {
                    let error =
                        classify_schema(backend, &legacy.sha256, &legacy.versions).unwrap_err();
                    assert!(
                        error
                            .to_string()
                            .contains("incomplete retired migration chain")
                    );
                }
                assert!(
                    classify_schema(backend, &legacy.sha256, &[CHANNEL_BASELINE_VERSION.into()])
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn excessive_catalog_objects_and_definitions_fail_before_encoding() {
        let mut objects = vec![SchemaObject {
            kind: "function".into(),
            name: "oversized".into(),
            definition: "x".repeat(MAX_DEFINITION_BYTES + 1),
        }];
        assert!(
            catalog_digest("postgres", &mut objects)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
        let mut objects = (0..=MAX_SCHEMA_OBJECTS)
            .map(|index| SchemaObject {
                kind: "table".into(),
                name: index.to_string(),
                definition: String::new(),
            })
            .collect::<Vec<_>>();
        assert!(
            catalog_digest("sqlite", &mut objects)
                .unwrap_err()
                .to_string()
                .contains("budget")
        );
    }
}
