//! Current-schema persistence adapter for Portable Config.
//!
//! This module deliberately exposes only target facts required by Preview and
//! Apply. The table registry is an adapter detail and must be replaced if a
//! later schema re-groups configuration aggregates.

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
pub use models::{
    PortableConfigApplyApiKey, PortableConfigApplyCreditAccount, PortableConfigApplyGraph,
    PortableConfigApplyLogicalModel, PortableConfigApplyModelBinding, PortableConfigApplyPatchRule,
    PortableConfigApplyPatchVariant, PortableConfigApplyPhysicalModel,
    PortableConfigApplyPriceBand, PortableConfigApplyPriceItem, PortableConfigApplyPromotion,
    PortableConfigApplyProvider, PortableConfigApplyProviderCredential,
    PortableConfigApplyRateCard, PortableConfigApplyRateVersion, PortableConfigApplySource,
    PortableConfigApplySourceSelection, PortableConfigApplyTimeWindow,
};
#[cfg(test)]
pub use snapshot::SnapshotTestBarrier;
pub use snapshot::{
    ConfigurationSnapshotError, DownstreamApiKeySnapshot, DownstreamKeySelectionSummary,
    LogicalModelSnapshot, ModelRateCardBindingSnapshot, ModelSourceBindingSnapshot,
    PhysicalModelSnapshot, PortableConfigSnapshot, PromotionSnapshot, ProviderApiKeySnapshot,
    ProviderSnapshot, RateCardPriceBandSnapshot, RateCardPriceItemSnapshot, RateCardSnapshot,
    RateCardTimeWindowSnapshot, RateCardVersionSnapshot, RequestPatchRuleSnapshot,
    RequestPatchVariantSnapshot, SnapshotExportCounts, SourceSnapshot,
};

use std::collections::BTreeSet;

use cyder_domain::portable_config::{
    ConfigurationTargetEligibility, MAX_MANIFEST_COUNT, PortableConfigStatus, SafeInsertSummary,
    SafeLastImport, SafeModuleSummary,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Integer, Text},
};
use serde::{Deserialize, Serialize};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

pub const PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION: i32 = 1;
pub const PORTABLE_CONFIG_RECEIPT_RESOURCE_SCHEMA_VERSION: i32 = 1;

/// The current physical registry is intentionally not part of the V1 wire
/// contract. R9.9 may replace this list with its consolidated schema adapter.
pub const CONFIGURATION_REGISTRY_TABLES: [&str; 15] = [
    "provider",
    "upstream_source",
    "provider_api_key",
    "model",
    "model_source_binding",
    "logical_model",
    "request_patch_variant",
    "request_patch_rule",
    "rate_card",
    "rate_card_version",
    "rate_card_price_band",
    "rate_card_price_item",
    "rate_card_tou_window",
    "model_rate_card_binding",
    "promotion",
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
pub struct PortableConfigImportReceipt {
    pub manifest_id: String,
    pub package_digest: String,
    pub container_version: i32,
    pub resource_schema_version: i32,
    pub exported_at: i64,
    pub applied_at: i64,
    pub module_counts_json: String,
    pub apply_summary_json: String,
}

impl PortableConfigImportReceipt {
    pub fn safe_last_import(&self) -> Option<SafeLastImport> {
        let modules: SafeModuleSummary = serde_json::from_str(&self.module_counts_json).ok()?;
        let inserted: SafeInsertSummary = serde_json::from_str(&self.apply_summary_json).ok()?;
        Some(SafeLastImport {
            container_version: u16::try_from(self.container_version).ok()?,
            resource_schema_version: u16::try_from(self.resource_schema_version).ok()?,
            exported_at: self.exported_at,
            applied_at: self.applied_at,
            modules,
            inserted,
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
    #[error("portable config receipt contains invalid identity")]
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
    #[diesel(sql_type = Text)]
    package_digest: String,
    #[diesel(sql_type = Integer)]
    container_version: i32,
    #[diesel(sql_type = Integer)]
    resource_schema_version: i32,
    #[diesel(sql_type = BigInt)]
    exported_at: i64,
    #[diesel(sql_type = BigInt)]
    applied_at: i64,
    #[diesel(sql_type = Text)]
    module_counts_json: String,
    #[diesel(sql_type = Text)]
    apply_summary_json: String,
}

pub struct PortableConfigRepository;

impl PortableConfigRepository {
    pub async fn insert_receipt(
        database: &DatabaseRuntime,
        receipt: PortableConfigImportReceipt,
    ) -> Result<bool, PortableConfigRepositoryError> {
        validate_receipt_identity(&receipt.manifest_id, &receipt.package_digest)?;
        if receipt.container_version != PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION
            || receipt.resource_schema_version != PORTABLE_CONFIG_RECEIPT_RESOURCE_SCHEMA_VERSION
            || receipt.exported_at < 0
            || receipt.applied_at < 0
            || receipt.safe_last_import().is_none()
        {
            return Err(PortableConfigRepositoryError::InvalidReceipt);
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let changed = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(
                                "INSERT INTO portable_config_import_receipt (
                                    manifest_id, package_digest, container_version,
                                    resource_schema_version, exported_at, applied_at,
                                    module_counts_json, apply_summary_json
                                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                                ON CONFLICT (manifest_id) DO NOTHING",
                            )
                            .bind::<Text, _>(&receipt.manifest_id)
                            .bind::<Text, _>(&receipt.package_digest)
                            .bind::<Integer, _>(receipt.container_version)
                            .bind::<Integer, _>(receipt.resource_schema_version)
                            .bind::<BigInt, _>(receipt.exported_at)
                            .bind::<BigInt, _>(receipt.applied_at)
                            .bind::<Text, _>(&receipt.module_counts_json)
                            .bind::<Text, _>(&receipt.apply_summary_json),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "portable config receipt insert failed: {error}"
                            )))
                        })?;
                        Ok(changed > 0)
                    })
                })
            })
            .await
            .map_err(PortableConfigRepositoryError::from)
    }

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
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "portable config eligibility query failed: {error}"
                                )))
                            })?;
                            let count = u64::try_from(row.count).map_err(|_| {
                                PersistenceError::DatabaseFatal(Some(
                                    "portable config count was negative".to_string(),
                                ))
                            })?;
                            if count > MAX_MANIFEST_COUNT as u64 {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "portable config registry exceeds V1 count bound".to_string(),
                                )));
                            }
                            tables.push(ConfigurationTableCount {
                                table: table.to_string(),
                                count,
                            });
                        }
                        let rows = diesel_async::RunQueryDsl::load::<VerifierRow>(
                            diesel::sql_query(
                                "SELECT api_key_hash FROM api_key \
                                 WHERE deleted_at IS NULL ORDER BY api_key_hash",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "portable config key inventory query failed: {error}"
                            )))
                        })?;
                        let key_verifiers = rows
                            .into_iter()
                            .map(|row| row.api_key_hash)
                            .collect::<BTreeSet<_>>();
                        Ok(ConfigurationEligibilitySnapshot {
                            tables,
                            key_verifiers,
                        })
                    })
                })
            })
            .await
            .map_err(PortableConfigRepositoryError::from)
    }

    pub async fn receipt_lookup(
        database: &DatabaseRuntime,
        manifest_id: &str,
        package_digest: &str,
    ) -> Result<PortableConfigReceiptLookup, PortableConfigRepositoryError> {
        validate_receipt_identity(manifest_id, package_digest)?;
        let manifest_id = manifest_id.to_string();
        let package_digest = package_digest.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let by_manifest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
                            diesel::sql_query(
                                "SELECT manifest_id, package_digest, container_version, \
                                 resource_schema_version, exported_at, applied_at, \
                                 module_counts_json, apply_summary_json \
                                 FROM portable_config_import_receipt WHERE manifest_id = $1",
                            )
                            .bind::<Text, _>(&manifest_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "portable config receipt lookup failed: {error}"
                            )))
                        })?;
                        let by_digest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
                            diesel::sql_query(
                                "SELECT manifest_id, package_digest, container_version, \
                                 resource_schema_version, exported_at, applied_at, \
                                 module_counts_json, apply_summary_json \
                                 FROM portable_config_import_receipt WHERE package_digest = $1",
                            )
                            .bind::<Text, _>(&package_digest),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "portable config digest lookup failed: {error}"
                            )))
                        })?;
                        let manifest_receipt = by_manifest
                            .into_iter()
                            .next()
                            .map(PortableConfigImportReceipt::from);
                        let digest_receipt = by_digest
                            .into_iter()
                            .next()
                            .map(PortableConfigImportReceipt::from);
                        Ok(match (manifest_receipt, digest_receipt) {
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
                    })
                })
            })
            .await
            .map_err(PortableConfigRepositoryError::from)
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
                                "SELECT manifest_id, package_digest, container_version, \
                                 resource_schema_version, exported_at, applied_at, \
                                 module_counts_json, apply_summary_json \
                                 FROM portable_config_import_receipt \
                                 ORDER BY applied_at DESC LIMIT 1",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "portable config last receipt lookup failed: {error}"
                            )))
                        })?;
                        Ok(rows
                            .into_iter()
                            .next()
                            .map(PortableConfigImportReceipt::from))
                    })
                })
            })
            .await
            .map_err(PortableConfigRepositoryError::from)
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

impl From<ReceiptRow> for PortableConfigImportReceipt {
    fn from(row: ReceiptRow) -> Self {
        Self {
            manifest_id: row.manifest_id,
            package_digest: row.package_digest,
            container_version: row.container_version,
            resource_schema_version: row.resource_schema_version,
            exported_at: row.exported_at,
            applied_at: row.applied_at,
            module_counts_json: row.module_counts_json,
            apply_summary_json: row.apply_summary_json,
        }
    }
}

fn validate_receipt_identity(
    manifest_id: &str,
    package_digest: &str,
) -> Result<(), PortableConfigRepositoryError> {
    if manifest_id.len() != 36
        || package_digest.len() != 64
        || !package_digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        || package_digest != package_digest.to_ascii_lowercase()
        || uuid::Uuid::parse_str(manifest_id).is_err()
    {
        return Err(PortableConfigRepositoryError::InvalidReceipt);
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn eligibility_empty_target_is_clean() {
    let database =
        crate::TestDatabase::new_sqlite_default("r94-r95-portable-config-eligibility-unit.sqlite")
            .await;
    let snapshot = PortableConfigRepository::configuration_eligibility(&database.runtime())
        .await
        .expect("empty eligibility should be readable");
    assert!(snapshot.is_clean());
    assert_eq!(snapshot.tables.len(), CONFIGURATION_REGISTRY_TABLES.len());
}
