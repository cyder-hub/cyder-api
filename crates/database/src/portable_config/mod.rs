//! Terminal-schema persistence boundary for Portable Config V1/V2 recovery.

mod apply;
mod models;
mod snapshot;

#[cfg(test)]
mod tests;

pub use apply::{
    PortableConfigApplyError, PortableConfigApplyOutcome, PortableConfigApplyResult, apply,
    apply_with_commit_hook,
};
#[cfg(test)]
pub use apply::{clear_apply_failpoint, set_apply_failpoint};
pub use models::*;
#[cfg(test)]
pub use snapshot::SnapshotTestBarrier;
pub use snapshot::*;

use std::collections::BTreeSet;

use cyder_domain::portable_config::{
    ConfigurationTargetEligibility, PortableConfigStatus, SafeInsertSummary, SafeLastImport,
    SafeModuleSummary,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, SmallInt, Text},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

pub const PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION: i16 = 1;
pub const PORTABLE_CONFIG_RECEIPT_PAYLOAD_SCHEMA_VERSION: i16 = 1;

pub const CONFIGURATION_REGISTRY_TABLES: [&str; 15] = [
    "provider",
    "provider_version",
    "upstream_source",
    "upstream_source_version",
    "provider_credential",
    "model",
    "model_version",
    "model_version_source_binding",
    "logical_model",
    "logical_model_version",
    "request_patch_variant",
    "request_patch_variant_version",
    "rate_card",
    "rate_card_version",
    "pricing_adjustment",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationTableCount {
    pub table: String,
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigurationEligibilitySnapshot {
    pub tables: Vec<ConfigurationTableCount>,
    pub key_verifiers: BTreeSet<String>,
}

impl ConfigurationEligibilitySnapshot {
    pub fn is_clean(&self) -> bool {
        self.tables.iter().all(|table| table.count == 0)
    }

    pub fn total_configuration_rows(&self) -> u64 {
        self.tables
            .iter()
            .map(|table| table.count)
            .try_fold(0_u64, u64::checked_add)
            .unwrap_or(u64::MAX)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigReceiptSummaryV1 {
    pub modules: SafeModuleSummary,
    pub inserted: SafeInsertSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigImportReceipt {
    pub manifest_id: String,
    pub package_digest: [u8; 32],
    pub container_version: i16,
    pub resource_schema_version: i16,
    pub exported_at: i64,
    pub applied_at: i64,
    pub payload_schema_version: i16,
    pub summary_payload: String,
    pub summary_sha256: [u8; 32],
}

impl PortableConfigImportReceipt {
    pub fn try_new(
        manifest_id: String,
        package_digest: [u8; 32],
        resource_schema_version: i16,
        exported_at: i64,
        applied_at: i64,
        summary: PortableConfigReceiptSummaryV1,
    ) -> Result<Self, PortableConfigRepositoryError> {
        validate_manifest_id(&manifest_id)?;
        if !matches!(resource_schema_version, 1 | 2) || exported_at < 0 || applied_at < exported_at
        {
            return Err(PortableConfigRepositoryError::InvalidReceipt);
        }
        let summary_payload = serde_json::to_string(&summary)
            .map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?;
        if summary_payload.as_bytes().len()
            > cyder_domain::portable_config::MAX_PORTABLE_RECEIPT_BYTES
        {
            return Err(PortableConfigRepositoryError::InvalidReceipt);
        }
        let summary_sha256 = Sha256::digest(summary_payload.as_bytes()).into();
        Ok(Self {
            manifest_id,
            package_digest,
            container_version: PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION,
            resource_schema_version,
            exported_at,
            applied_at,
            payload_schema_version: PORTABLE_CONFIG_RECEIPT_PAYLOAD_SCHEMA_VERSION,
            summary_payload,
            summary_sha256,
        })
    }

    pub fn package_digest_hex(&self) -> String {
        self.package_digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub fn safe_last_import(&self) -> Option<SafeLastImport> {
        let actual_summary_sha256: [u8; 32] =
            Sha256::digest(self.summary_payload.as_bytes()).into();
        if self.container_version != PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION
            || self.payload_schema_version != PORTABLE_CONFIG_RECEIPT_PAYLOAD_SCHEMA_VERSION
            || !matches!(self.resource_schema_version, 1 | 2)
            || self.summary_sha256 != actual_summary_sha256
        {
            return None;
        }
        let summary: PortableConfigReceiptSummaryV1 =
            serde_json::from_str(&self.summary_payload).ok()?;
        (serde_json::to_string(&summary).ok()? == self.summary_payload).then_some(SafeLastImport {
            container_version: self.container_version as u16,
            resource_schema_version: self.resource_schema_version as u16,
            exported_at: self.exported_at,
            applied_at: self.applied_at,
            modules: summary.modules,
            inserted: summary.inserted,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortableConfigReceiptLookup {
    None,
    Exact(PortableConfigImportReceipt),
    ManifestConflict,
    DigestConflict,
}

#[derive(Debug, thiserror::Error)]
pub enum PortableConfigRepositoryError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("portable config receipt is invalid")]
    InvalidReceipt,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct VerifierRow {
    #[diesel(sql_type = Text)]
    api_key_hash: String,
}

#[derive(QueryableByName)]
struct ReceiptRow {
    #[diesel(sql_type = Text)]
    manifest_id: String,
    #[diesel(sql_type = Binary)]
    package_digest: Vec<u8>,
    #[diesel(sql_type = SmallInt)]
    container_version: i16,
    #[diesel(sql_type = SmallInt)]
    resource_schema_version: i16,
    #[diesel(sql_type = BigInt)]
    exported_at: i64,
    #[diesel(sql_type = BigInt)]
    applied_at: i64,
    #[diesel(sql_type = SmallInt)]
    payload_schema_version: i16,
    #[diesel(sql_type = Text)]
    summary_payload: String,
    #[diesel(sql_type = Binary)]
    summary_sha256: Vec<u8>,
}

impl TryFrom<ReceiptRow> for PortableConfigImportReceipt {
    type Error = PortableConfigRepositoryError;

    fn try_from(row: ReceiptRow) -> Result<Self, Self::Error> {
        let receipt = Self {
            manifest_id: row.manifest_id,
            package_digest: row
                .package_digest
                .try_into()
                .map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?,
            container_version: row.container_version,
            resource_schema_version: row.resource_schema_version,
            exported_at: row.exported_at,
            applied_at: row.applied_at,
            payload_schema_version: row.payload_schema_version,
            summary_payload: row.summary_payload,
            summary_sha256: row
                .summary_sha256
                .try_into()
                .map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?,
        };
        receipt
            .safe_last_import()
            .ok_or(PortableConfigRepositoryError::InvalidReceipt)?;
        Ok(receipt)
    }
}

pub struct PortableConfigRepository;

impl PortableConfigRepository {
    pub async fn configuration_eligibility(
        database: &DatabaseRuntime,
    ) -> Result<ConfigurationEligibilitySnapshot, PortableConfigRepositoryError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let mut tables = Vec::with_capacity(CONFIGURATION_REGISTRY_TABLES.len());
                        for table in CONFIGURATION_REGISTRY_TABLES {
                            let row = diesel_async::RunQueryDsl::get_result::<CountRow>(
                                diesel::sql_query(format!("SELECT COUNT(*) AS count FROM {table}")),
                                &mut **conn,
                            )
                            .await
                            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                            let count = u64::try_from(row.count).map_err(|_| {
                                PersistenceError::DatabaseFatal(Some("negative Portable Config row count".to_string()))
                            })?;
                            if count > cyder_domain::portable_config::v2::MAX_RESOURCE_ITEMS as u64 {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "Portable Config registry exceeds item bound".to_string(),
                                )));
                            }
                            tables.push(ConfigurationTableCount { table: table.to_string(), count });
                        }
                        let rows = diesel_async::RunQueryDsl::load::<VerifierRow>(
                            diesel::sql_query(
                                "SELECT api_key_hash FROM api_key_credential WHERE revoked_at IS NULL AND api_key_hash IS NOT NULL ORDER BY api_key_hash",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        Ok(ConfigurationEligibilitySnapshot {
                            tables,
                            key_verifiers: rows.into_iter().map(|row| row.api_key_hash).collect(),
                        })
                    })
                })
            })
            .await
            .map_err(Into::into)
    }

    pub async fn receipt_lookup(
        database: &DatabaseRuntime,
        manifest_id: &str,
        package_digest_hex: &str,
    ) -> Result<PortableConfigReceiptLookup, PortableConfigRepositoryError> {
        validate_manifest_id(manifest_id)?;
        let package_digest = parse_digest(package_digest_hex)?;
        let manifest_id = manifest_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let columns = "manifest_id, package_digest, container_version, resource_schema_version, exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256";
                        let by_manifest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
                            diesel::sql_query(format!("SELECT {columns} FROM portable_config_import_receipt WHERE manifest_id = $1"))
                                .bind::<Text, _>(&manifest_id),
                            &mut **conn,
                        ).await.map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        let by_digest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
                            diesel::sql_query(format!("SELECT {columns} FROM portable_config_import_receipt WHERE package_digest = $1"))
                                .bind::<Binary, _>(package_digest.to_vec()),
                            &mut **conn,
                        ).await.map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        classify_receipts(by_manifest, by_digest, &manifest_id, package_digest)
                            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))
                    })
                })
            })
            .await
            .map_err(Into::into)
    }

    pub async fn last_receipt(
        database: &DatabaseRuntime,
    ) -> Result<Option<PortableConfigImportReceipt>, PortableConfigRepositoryError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let rows = diesel_async::RunQueryDsl::load::<ReceiptRow>(
                            diesel::sql_query(
                                "SELECT manifest_id, package_digest, container_version, resource_schema_version, exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256 FROM portable_config_import_receipt ORDER BY applied_at DESC, manifest_id DESC LIMIT 1",
                            ),
                            &mut **conn,
                        ).await.map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
                        rows.into_iter().next().map(TryInto::try_into).transpose()
                            .map_err(|error: PortableConfigRepositoryError| PersistenceError::DatabaseFatal(Some(error.to_string())))
                    })
                })
            })
            .await
            .map_err(Into::into)
    }

    pub fn status_projection(
        eligibility: &ConfigurationEligibilitySnapshot,
        receipt: Option<&PortableConfigImportReceipt>,
        activation: cyder_domain::portable_config::ActivationState,
    ) -> PortableConfigStatus {
        PortableConfigStatus {
            activation_state: activation,
            configuration_target_eligibility: if eligibility.is_clean() {
                ConfigurationTargetEligibility::Clean
            } else {
                ConfigurationTargetEligibility::NonEmpty
            },
            last_import: receipt.and_then(PortableConfigImportReceipt::safe_last_import),
        }
    }
}

fn classify_receipts(
    by_manifest: Vec<ReceiptRow>,
    by_digest: Vec<ReceiptRow>,
    manifest_id: &str,
    package_digest: [u8; 32],
) -> Result<PortableConfigReceiptLookup, PortableConfigRepositoryError> {
    let left: Option<PortableConfigImportReceipt> = by_manifest
        .into_iter()
        .next()
        .map(TryInto::try_into)
        .transpose()?;
    let right: Option<PortableConfigImportReceipt> = by_digest
        .into_iter()
        .next()
        .map(TryInto::try_into)
        .transpose()?;
    Ok(match (left, right) {
        (None, None) => PortableConfigReceiptLookup::None,
        (Some(receipt), None) if receipt.package_digest == package_digest => {
            PortableConfigReceiptLookup::Exact(receipt)
        }
        (None, Some(receipt)) if receipt.manifest_id == manifest_id => {
            PortableConfigReceiptLookup::Exact(receipt)
        }
        (Some(left), Some(right))
            if left.manifest_id == right.manifest_id
                && left.package_digest == right.package_digest
                && left.manifest_id == manifest_id
                && left.package_digest == package_digest =>
        {
            PortableConfigReceiptLookup::Exact(left)
        }
        (Some(_), _) => PortableConfigReceiptLookup::ManifestConflict,
        (_, Some(_)) => PortableConfigReceiptLookup::DigestConflict,
    })
}

pub(crate) fn parse_digest(value: &str) -> Result<[u8; 32], PortableConfigRepositoryError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(PortableConfigRepositoryError::InvalidReceipt);
    }
    let mut output = [0_u8; 32];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        output[index] = u8::from_str_radix(
            std::str::from_utf8(pair).map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?,
            16,
        )
        .map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?;
    }
    Ok(output)
}

fn validate_manifest_id(value: &str) -> Result<(), PortableConfigRepositoryError> {
    let parsed =
        uuid::Uuid::parse_str(value).map_err(|_| PortableConfigRepositoryError::InvalidReceipt)?;
    if parsed.get_version_num() != 4 || parsed.hyphenated().to_string() != value {
        return Err(PortableConfigRepositoryError::InvalidReceipt);
    }
    Ok(())
}
