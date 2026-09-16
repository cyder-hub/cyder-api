//! One-transaction read adapter for the terminal Portable Config V2 graph.
//!
//! Only current, non-deleted configuration is projected. Historical versions,
//! revoked credentials, runtime facts, and monetary state never cross this
//! persistence boundary.

use std::{collections::BTreeSet, sync::Arc};

use cyder_domain::{
    canonical::ContentDigest, cost::rate_card::ValidatedPricingPayloadV1, enums::ModelKind,
    portable_config::v2::MAX_RESOURCE_ITEMS, provider::balance::ProviderBalanceQueryConfig,
    request_patch::RequestPatchRulesPayload,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Bool, Integer, Nullable, Text},
};
use diesel_async::AsyncConnection;
use thiserror::Error;
use tokio::sync::Notify;

use crate::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

macro_rules! load_rows {
    ($conn:expr, $sql:expr, $row:ty, $table:literal) => {{
        let rows = diesel_async::RunQueryDsl::load::<$row>(diesel::sql_query($sql), &mut *$conn)
            .await
            .map_err(|error| db_error(concat!("load ", $table), error))?;
        check_row_count($table, rows.len())?;
        Ok::<Vec<$row>, ConfigurationSnapshotError>(rows)
    }};
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderSnapshot {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub credential_selection_mode: String,
    pub default_source_id: Option<i64>,
    pub balance_query_config: Option<ProviderBalanceQueryConfig>,
}

impl std::fmt::Debug for ProviderSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderSnapshot")
            .field("id", &self.id)
            .field("provider_key", &self.provider_key)
            .field("name", &self.name)
            .field("is_enabled", &self.is_enabled)
            .field("credential_selection_mode", &self.credential_selection_mode)
            .field("default_source_id", &self.default_source_id)
            .field(
                "balance_query_config",
                &self.balance_query_config.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSnapshot {
    pub id: i64,
    pub provider_id: i64,
    pub wire_family: String,
    pub profile_type: String,
    pub reported_cost_profile: String,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderCredentialSnapshot {
    pub id: i64,
    pub provider_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret: StoredProviderSecretEnvelopeState,
    pub is_enabled: bool,
}

impl std::fmt::Debug for ProviderCredentialSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderCredentialSnapshot")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("description", &self.description)
            .field("is_enabled", &self.is_enabled)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalModelSnapshot {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub model_kind: String,
    pub source_selection_mode: String,
    pub billing_mode: String,
    pub current_rate_card_id: Option<i64>,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSourceBindingSnapshot {
    pub model_id: i64,
    pub model_version_id: i64,
    pub source_id: i64,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalModelSnapshot {
    pub id: i64,
    pub public_name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchVariantSnapshot {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub rules_schema_version: i32,
    pub rules_payload: String,
    pub payload_hash: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardSnapshot {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub currency_code: String,
    pub archived_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionSnapshot {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub pricing_schema_version: i32,
    pub pricing_payload: String,
    pub payload_hash: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingAdjustmentSnapshot {
    pub id: i64,
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DownstreamApiKeySnapshot {
    pub id: i64,
    pub credential_id: i64,
    pub api_key_hash: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<i64>,
    pub account_currency: String,
    pub secret: StoredSecretEnvelopeState,
}

impl std::fmt::Debug for DownstreamApiKeySnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DownstreamApiKeySnapshot")
            .field("id", &self.id)
            .field("credential_id", &self.credential_id)
            .field("name", &self.name)
            .field("description", &self.description)
            .field("expires_at", &self.expires_at)
            .field("account_currency", &self.account_currency)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DownstreamKeySelectionSummary {
    pub total: u64,
    pub included: u64,
    pub skipped_deleted: u64,
    pub skipped_disabled: u64,
    pub skipped_expired: u64,
    pub skipped_invalid_credential: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotExportCounts {
    pub providers: u64,
    pub sources: u64,
    pub provider_credentials: u64,
    pub physical_models: u64,
    pub source_bindings: u64,
    pub logical_models: u64,
    pub patch_variants: u64,
    pub patch_rules: u64,
    pub rate_cards: u64,
    pub rate_versions: u64,
    pub price_bands: u64,
    pub price_items: u64,
    pub time_windows: u64,
    pub model_rate_card_bindings: u64,
    pub pricing_adjustments: u64,
    pub api_keys: u64,
}

impl SnapshotExportCounts {
    pub fn total(&self) -> u64 {
        [
            self.providers,
            self.sources,
            self.provider_credentials,
            self.physical_models,
            self.source_bindings,
            self.logical_models,
            self.patch_variants,
            self.patch_rules,
            self.rate_cards,
            self.rate_versions,
            self.price_bands,
            self.price_items,
            self.time_windows,
            self.model_rate_card_bindings,
            self.pricing_adjustments,
            self.api_keys,
        ]
        .into_iter()
        .try_fold(0_u64, u64::checked_add)
        .unwrap_or(u64::MAX)
    }
}

pub struct PortableConfigSnapshot {
    pub providers: Vec<ProviderSnapshot>,
    pub sources: Vec<SourceSnapshot>,
    pub provider_credentials: Vec<ProviderCredentialSnapshot>,
    pub physical_models: Vec<PhysicalModelSnapshot>,
    pub source_bindings: Vec<ModelSourceBindingSnapshot>,
    pub logical_models: Vec<LogicalModelSnapshot>,
    pub patch_variants: Vec<RequestPatchVariantSnapshot>,
    pub rate_cards: Vec<RateCardSnapshot>,
    pub rate_versions: Vec<RateCardVersionSnapshot>,
    pub pricing_adjustments: Vec<PricingAdjustmentSnapshot>,
    pub downstream_api_keys: Vec<DownstreamApiKeySnapshot>,
    pub downstream_key_selection: DownstreamKeySelectionSummary,
}

impl std::fmt::Debug for PortableConfigSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PortableConfigSnapshot")
            .field("counts", &self.counts())
            .field("downstream_key_selection", &self.downstream_key_selection)
            .finish()
    }
}

impl PortableConfigSnapshot {
    pub async fn load(
        database: &DatabaseRuntime,
        export_now: i64,
    ) -> Result<Self, ConfigurationSnapshotError> {
        Self::load_internal(database, export_now, SnapshotBarrierHook::default()).await
    }

    #[cfg(test)]
    pub async fn load_with_barrier(
        database: &DatabaseRuntime,
        export_now: i64,
        barrier: &SnapshotTestBarrier,
    ) -> Result<Self, ConfigurationSnapshotError> {
        Self::load_internal(database, export_now, barrier.hook()).await
    }

    pub fn counts(&self) -> SnapshotExportCounts {
        let (patch_rules, price_bands, price_items, time_windows) = self
            .embedded_counts()
            .unwrap_or((u64::MAX, u64::MAX, u64::MAX, u64::MAX));
        SnapshotExportCounts {
            providers: checked_len(self.providers.len()),
            sources: checked_len(self.sources.len()),
            provider_credentials: checked_len(self.provider_credentials.len()),
            physical_models: checked_len(self.physical_models.len()),
            source_bindings: checked_len(self.source_bindings.len()),
            logical_models: checked_len(self.logical_models.len()),
            patch_variants: checked_len(self.patch_variants.len()),
            patch_rules,
            rate_cards: checked_len(self.rate_cards.len()),
            rate_versions: checked_len(self.rate_versions.len()),
            price_bands,
            price_items,
            time_windows,
            model_rate_card_bindings: checked_len(
                self.physical_models
                    .iter()
                    .filter(|model| model.current_rate_card_id.is_some())
                    .count(),
            ),
            pricing_adjustments: checked_len(self.pricing_adjustments.len()),
            api_keys: checked_len(self.downstream_api_keys.len()),
        }
    }

    fn embedded_counts(&self) -> Result<(u64, u64, u64, u64), ConfigurationSnapshotError> {
        let mut patch_rules = 0_u64;
        for patch in &self.patch_variants {
            if patch.rules_schema_version != 1 {
                return Err(integrity("Patch rules schema is unsupported"));
            }
            let payload = RequestPatchRulesPayload::decode(
                &patch.rules_payload,
                ContentDigest::try_from_slice(&patch.payload_hash)
                    .map_err(|_| integrity("Patch payload hash is invalid"))?,
            )
            .map_err(|_| integrity("Patch payload is invalid"))?;
            patch_rules = add_count(patch_rules, payload.rules().len())?;
        }

        let mut price_bands = 0_u64;
        let mut price_items = 0_u64;
        let mut time_windows = 0_u64;
        for version in &self.rate_versions {
            if version.pricing_schema_version != 1 {
                return Err(integrity("Pricing schema is unsupported"));
            }
            let card = self
                .rate_cards
                .iter()
                .find(|card| card.id == version.rate_card_id)
                .ok_or_else(|| integrity("Rate Version Card is missing"))?;
            let pricing = ValidatedPricingPayloadV1::decode(
                parse_model_kind(&card.model_kind)?,
                &version.pricing_payload,
                ContentDigest::try_from_slice(&version.payload_hash)
                    .map_err(|_| integrity("Pricing payload hash is invalid"))?,
            )
            .map_err(|_| integrity("Pricing payload is invalid"))?;
            for profile in pricing.payload().standard.iter().chain(
                pricing.payload().scheduled.iter().flat_map(|scheduled| {
                    [&scheduled.default_profile, &scheduled.alternate_profile]
                }),
            ) {
                price_bands = add_count(price_bands, 1 + profile.tiers.len())?;
                price_items = add_count(price_items, profile.base.items.len())?;
                for tier in &profile.tiers {
                    price_items = add_count(price_items, tier.items.len())?;
                }
            }
            if let Some(scheduled) = &pricing.payload().scheduled {
                time_windows = add_count(time_windows, scheduled.windows.len())?;
            }
        }
        Ok((patch_rules, price_bands, price_items, time_windows))
    }

    async fn load_internal(
        database: &DatabaseRuntime,
        export_now: i64,
        barrier: SnapshotBarrierHook,
    ) -> Result<Self, ConfigurationSnapshotError> {
        if export_now < 0 {
            return Err(ConfigurationSnapshotError::InvalidExportTime);
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        conn.transaction(async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|error| db_error("set snapshot isolation", error))?;
                            }
                            let providers = load_rows!(conn, "SELECT p.id, p.provider_key, v.name, v.is_enabled, CAST(v.credential_selection_mode AS TEXT) AS credential_selection_mode, v.default_source_id, p.balance_query_config_json FROM provider p JOIN provider_version v ON v.id = p.current_version_id AND v.provider_id = p.id WHERE p.deleted_at IS NULL ORDER BY p.provider_key, p.id", ProviderRow, "provider")?;
                            barrier.pause().await;
                            let sources = load_rows!(conn, "SELECT s.id, s.provider_id, CAST(s.wire_family AS TEXT) AS wire_family, CAST(s.profile_type AS TEXT) AS profile_type, CAST(v.reported_cost_profile AS TEXT) AS reported_cost_profile, v.base_url, v.use_proxy, v.chat_completions_enabled, v.chat_completions_path_override, v.embeddings_enabled, v.embeddings_path_override, v.rerank_enabled, v.rerank_path_override, v.is_enabled FROM upstream_source s JOIN upstream_source_version v ON v.id = s.current_version_id AND v.source_id = s.id JOIN provider p ON p.id = s.provider_id AND p.deleted_at IS NULL WHERE s.deleted_at IS NULL ORDER BY s.provider_id, s.wire_family, s.id", SourceRow, "upstream_source")?;
                            let provider_credentials = load_rows!(conn, "SELECT c.id, c.provider_id, c.description, c.key_prefix, c.key_last4, c.secret_ciphertext, c.secret_nonce, c.secret_format_version, c.secret_key_fingerprint, c.secret_hmac, c.is_enabled FROM provider_credential c JOIN provider p ON p.id = c.provider_id AND p.deleted_at IS NULL WHERE c.deleted_at IS NULL ORDER BY c.provider_id, c.id", ProviderCredentialRow, "provider_credential")?;
                            let physical_models = load_rows!(conn, "SELECT m.id, m.provider_id, m.current_version_id, v.public_name, v.upstream_model_name, CAST(m.model_kind AS TEXT) AS model_kind, CAST(v.source_selection_mode AS TEXT) AS source_selection_mode, CAST(m.billing_mode AS TEXT) AS billing_mode, m.current_rate_card_id, v.is_enabled, v.direct_access_enabled FROM model m JOIN model_version v ON v.id = m.current_version_id AND v.model_id = m.id JOIN provider p ON p.id = m.provider_id AND p.deleted_at IS NULL WHERE m.deleted_at IS NULL ORDER BY v.public_name, m.id", PhysicalModelRow, "model")?;
                            let source_bindings = load_rows!(conn, "SELECT m.id AS model_id, b.model_version_id, b.source_id, b.is_default FROM model m JOIN model_version_source_binding b ON b.model_version_id = m.current_version_id JOIN upstream_source s ON s.id = b.source_id AND s.deleted_at IS NULL WHERE m.deleted_at IS NULL ORDER BY m.id, b.source_id", ModelSourceBindingRow, "model_version_source_binding")?;
                            let logical_models = load_rows!(conn, "SELECT l.id, v.public_name, l.description, CAST(l.model_kind AS TEXT) AS model_kind, v.target_model_id, v.is_enabled FROM logical_model l JOIN logical_model_version v ON v.id = l.current_version_id AND v.logical_model_id = l.id JOIN model m ON m.id = v.target_model_id AND m.deleted_at IS NULL WHERE l.deleted_at IS NULL ORDER BY v.public_name, l.id", LogicalModelRow, "logical_model")?;
                            let patch_variants = load_rows!(conn, "SELECT r.id, r.source_id, r.model_id, v.suffix, v.is_enabled, v.expose_in_models, CAST(v.rules_schema_version AS INTEGER) AS rules_schema_version, v.rules_payload, v.payload_hash FROM request_patch_variant r JOIN request_patch_variant_version v ON v.id = r.current_version_id AND v.variant_id = r.id JOIN upstream_source s ON s.id = r.source_id AND s.deleted_at IS NULL LEFT JOIN model m ON m.id = r.model_id WHERE r.deleted_at IS NULL AND (r.model_id IS NULL OR m.deleted_at IS NULL) ORDER BY r.source_id, r.model_id, v.suffix, r.id", RequestPatchVariantRow, "request_patch_variant")?;
                            let rate_cards = load_rows!(conn, "SELECT c.id, c.name_key, c.name, c.description, CAST(c.model_kind AS TEXT) AS model_kind, c.currency_code, c.archived_at FROM rate_card c WHERE c.archived_at IS NULL OR EXISTS (SELECT 1 FROM model m WHERE m.current_rate_card_id = c.id AND m.deleted_at IS NULL) ORDER BY c.name_key, c.id", RateCardRow, "rate_card")?;
                            let rate_versions = diesel_async::RunQueryDsl::load::<RateCardVersionRow>(diesel::sql_query("SELECT v.id, v.rate_card_id, v.version_no, v.effective_from, CAST(v.pricing_schema_version AS INTEGER) AS pricing_schema_version, v.pricing_payload, v.payload_hash FROM rate_card_version v JOIN rate_card c ON c.id = v.rate_card_id WHERE v.cancelled_at IS NULL AND (c.archived_at IS NULL OR EXISTS (SELECT 1 FROM model m WHERE m.current_rate_card_id = c.id AND m.deleted_at IS NULL)) AND (v.id = (SELECT current_v.id FROM rate_card_version current_v WHERE current_v.rate_card_id = v.rate_card_id AND current_v.cancelled_at IS NULL AND current_v.effective_from <= $1 ORDER BY current_v.effective_from DESC, current_v.id DESC LIMIT 1) OR v.id = (SELECT future_v.id FROM rate_card_version future_v WHERE future_v.rate_card_id = v.rate_card_id AND future_v.cancelled_at IS NULL AND future_v.effective_from > $1 ORDER BY future_v.effective_from ASC, future_v.id ASC LIMIT 1)) ORDER BY v.rate_card_id, v.effective_from, v.id").bind::<BigInt, _>(export_now), &mut *conn).await.map_err(|error| db_error("load rate_card_version", error))?;
                            check_row_count("rate_card_version", rate_versions.len())?;
                            let pricing_adjustments = diesel_async::RunQueryDsl::load::<PricingAdjustmentRow>(diesel::sql_query("SELECT a.id, a.model_id, a.name, a.description, a.factor_ppm, a.starts_at, a.ends_at, a.stopped_at FROM pricing_adjustment a JOIN model m ON m.id = a.model_id AND m.deleted_at IS NULL WHERE COALESCE(a.stopped_at, a.ends_at) > $1 ORDER BY a.model_id, a.starts_at, a.id").bind::<BigInt, _>(export_now), &mut *conn).await.map_err(|error| db_error("load pricing_adjustment", error))?;
                            check_row_count("pricing_adjustment", pricing_adjustments.len())?;
                            let downstream_keys = load_rows!(conn, "SELECT k.id, k.deleted_at, v.name, k.description, v.is_enabled, v.expires_at, c.id AS credential_id, c.api_key_hash, c.key_prefix, c.key_last4, c.secret_ciphertext, c.secret_nonce, c.secret_format_version, c.secret_key_fingerprint, a.id AS account_id, a.currency_code AS account_currency, a.status AS account_status, b.credit_account_id AS balance_account_id FROM api_key k JOIN api_key_version v ON v.id = k.current_version_id AND v.api_key_id = k.id LEFT JOIN api_key_credential c ON c.api_key_id = k.id AND c.revoked_at IS NULL LEFT JOIN credit_account a ON a.api_key_id = k.id LEFT JOIN credit_balance_projection b ON b.credit_account_id = a.id ORDER BY k.id", DownstreamApiKeyRow, "api_key")?;
                            Self::from_rows(providers, sources, provider_credentials, physical_models, source_bindings, logical_models, patch_variants, rate_cards, rate_versions, pricing_adjustments, downstream_keys, export_now)
                        }).await
                    })
                })
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    fn from_rows(
        providers: Vec<ProviderRow>,
        sources: Vec<SourceRow>,
        provider_credentials: Vec<ProviderCredentialRow>,
        physical_models: Vec<PhysicalModelRow>,
        source_bindings: Vec<ModelSourceBindingRow>,
        logical_models: Vec<LogicalModelRow>,
        patch_variants: Vec<RequestPatchVariantRow>,
        rate_cards: Vec<RateCardRow>,
        rate_versions: Vec<RateCardVersionRow>,
        pricing_adjustments: Vec<PricingAdjustmentRow>,
        downstream_keys: Vec<DownstreamApiKeyRow>,
        export_now: i64,
    ) -> Result<Self, ConfigurationSnapshotError> {
        let (downstream_api_keys, downstream_key_selection) =
            select_downstream_keys(downstream_keys, export_now)?;
        let snapshot = Self {
            providers: providers
                .into_iter()
                .map(ProviderSnapshot::try_from)
                .collect::<Result<_, _>>()?,
            sources: sources.into_iter().map(Into::into).collect(),
            provider_credentials: provider_credentials
                .into_iter()
                .map(ProviderCredentialSnapshot::try_from)
                .collect::<Result<_, _>>()?,
            physical_models: physical_models.into_iter().map(Into::into).collect(),
            source_bindings: source_bindings.into_iter().map(Into::into).collect(),
            logical_models: logical_models.into_iter().map(Into::into).collect(),
            patch_variants: patch_variants
                .into_iter()
                .map(RequestPatchVariantSnapshot::try_from)
                .collect::<Result<_, _>>()?,
            rate_cards: rate_cards.into_iter().map(Into::into).collect(),
            rate_versions: rate_versions
                .into_iter()
                .map(RateCardVersionSnapshot::try_from)
                .collect::<Result<_, _>>()?,
            pricing_adjustments: pricing_adjustments.into_iter().map(Into::into).collect(),
            downstream_api_keys,
            downstream_key_selection,
        };
        snapshot.validate_integrity()?;
        Ok(snapshot)
    }

    fn validate_integrity(&self) -> Result<(), ConfigurationSnapshotError> {
        let provider_ids = unique_ids("provider", self.providers.iter().map(|row| row.id))?;
        let source_ids = unique_ids("source", self.sources.iter().map(|row| row.id))?;
        let model_ids = unique_ids("model", self.physical_models.iter().map(|row| row.id))?;
        let rate_card_ids = unique_ids("rate_card", self.rate_cards.iter().map(|row| row.id))?;
        unique_ids(
            "provider_credential",
            self.provider_credentials.iter().map(|row| row.id),
        )?;
        unique_ids(
            "logical_model",
            self.logical_models.iter().map(|row| row.id),
        )?;
        unique_ids(
            "request_patch_variant",
            self.patch_variants.iter().map(|row| row.id),
        )?;
        unique_ids(
            "rate_card_version",
            self.rate_versions.iter().map(|row| row.id),
        )?;
        unique_ids(
            "pricing_adjustment",
            self.pricing_adjustments.iter().map(|row| row.id),
        )?;
        unique_ids("api_key", self.downstream_api_keys.iter().map(|row| row.id))?;
        for provider in &self.providers {
            if provider.id <= 0
                || provider.default_source_id.is_some_and(|id| {
                    !self
                        .sources
                        .iter()
                        .any(|source| source.id == id && source.provider_id == provider.id)
                })
            {
                return Err(integrity("Provider current Version is inconsistent"));
            }
        }
        for source in &self.sources {
            require_parent("Source Provider", source.provider_id, &provider_ids)?;
        }
        for credential in &self.provider_credentials {
            require_parent(
                "Provider Credential Provider",
                credential.provider_id,
                &provider_ids,
            )?;
            if !matches!(
                credential.secret,
                StoredProviderSecretEnvelopeState::Complete(_)
            ) {
                return Err(integrity("Provider Credential secret is incomplete"));
            }
        }
        for model in &self.physical_models {
            require_parent("Model Provider", model.provider_id, &provider_ids)?;
            if let Some(rate_card_id) = model.current_rate_card_id {
                require_parent("Model Rate Card", rate_card_id, &rate_card_ids)?;
            }
        }
        for binding in &self.source_bindings {
            require_parent("Model Binding Model", binding.model_id, &model_ids)?;
            require_parent("Model Binding Source", binding.source_id, &source_ids)?;
            let model = self
                .physical_models
                .iter()
                .find(|model| model.id == binding.model_id)
                .ok_or_else(|| integrity("Model Binding Model is missing"))?;
            let source = self
                .sources
                .iter()
                .find(|source| source.id == binding.source_id)
                .ok_or_else(|| integrity("Model Binding Source is missing"))?;
            if binding.model_version_id != model.current_version_id
                || model.provider_id != source.provider_id
            {
                return Err(integrity("Model Binding ownership is inconsistent"));
            }
        }
        for logical in &self.logical_models {
            require_parent("Logical Model target", logical.target_model_id, &model_ids)?;
        }
        for patch in &self.patch_variants {
            require_parent("Patch Source", patch.source_id, &source_ids)?;
            if let Some(model_id) = patch.model_id {
                require_parent("Patch Model", model_id, &model_ids)?;
            }
        }
        for version in &self.rate_versions {
            require_parent("Rate Version Card", version.rate_card_id, &rate_card_ids)?;
        }
        for adjustment in &self.pricing_adjustments {
            require_parent("Pricing Adjustment Model", adjustment.model_id, &model_ids)?;
        }
        self.embedded_counts()?;
        Ok(())
    }
}

#[derive(QueryableByName)]
struct ProviderRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    provider_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Text)]
    credential_selection_mode: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    default_source_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    balance_query_config_json: Option<String>,
}
impl TryFrom<ProviderRow> for ProviderSnapshot {
    type Error = ConfigurationSnapshotError;

    fn try_from(row: ProviderRow) -> Result<Self, Self::Error> {
        let balance_query_config = row
            .balance_query_config_json
            .map(|value| {
                let config = serde_json::from_str::<ProviderBalanceQueryConfig>(&value)
                    .map_err(|_| integrity("Provider balance query config is invalid"))?;
                config
                    .validate()
                    .map_err(|_| integrity("Provider balance query config is invalid"))?;
                Ok::<ProviderBalanceQueryConfig, ConfigurationSnapshotError>(config)
            })
            .transpose()?;
        Ok(Self {
            id: row.id,
            provider_key: row.provider_key,
            name: row.name,
            is_enabled: row.is_enabled,
            credential_selection_mode: row.credential_selection_mode,
            default_source_id: row.default_source_id,
            balance_query_config,
        })
    }
}

#[derive(QueryableByName)]
struct SourceRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    wire_family: String,
    #[diesel(sql_type = Text)]
    profile_type: String,
    #[diesel(sql_type = Text)]
    reported_cost_profile: String,
    #[diesel(sql_type = Text)]
    base_url: String,
    #[diesel(sql_type = Bool)]
    use_proxy: bool,
    #[diesel(sql_type = Nullable<Bool>)]
    chat_completions_enabled: Option<bool>,
    #[diesel(sql_type = Nullable<Text>)]
    chat_completions_path_override: Option<String>,
    #[diesel(sql_type = Nullable<Bool>)]
    embeddings_enabled: Option<bool>,
    #[diesel(sql_type = Nullable<Text>)]
    embeddings_path_override: Option<String>,
    #[diesel(sql_type = Nullable<Bool>)]
    rerank_enabled: Option<bool>,
    #[diesel(sql_type = Nullable<Text>)]
    rerank_path_override: Option<String>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
}
impl From<SourceRow> for SourceSnapshot {
    fn from(row: SourceRow) -> Self {
        Self {
            id: row.id,
            provider_id: row.provider_id,
            wire_family: row.wire_family,
            profile_type: row.profile_type,
            reported_cost_profile: row.reported_cost_profile,
            base_url: row.base_url,
            use_proxy: row.use_proxy,
            chat_completions_enabled: row.chat_completions_enabled,
            chat_completions_path_override: row.chat_completions_path_override,
            embeddings_enabled: row.embeddings_enabled,
            embeddings_path_override: row.embeddings_path_override,
            rerank_enabled: row.rerank_enabled,
            rerank_path_override: row.rerank_path_override,
            is_enabled: row.is_enabled,
        }
    }
}

#[derive(QueryableByName)]
struct ProviderCredentialRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    key_prefix: String,
    #[diesel(sql_type = Text)]
    key_last4: String,
    #[diesel(sql_type = Binary)]
    secret_ciphertext: Vec<u8>,
    #[diesel(sql_type = Binary)]
    secret_nonce: Vec<u8>,
    #[diesel(sql_type = Integer)]
    secret_format_version: i32,
    #[diesel(sql_type = Text)]
    secret_key_fingerprint: String,
    #[diesel(sql_type = Text)]
    secret_hmac: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
}
impl TryFrom<ProviderCredentialRow> for ProviderCredentialSnapshot {
    type Error = ConfigurationSnapshotError;
    fn try_from(row: ProviderCredentialRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            provider_id: row.provider_id,
            description: row.description,
            key_prefix: row.key_prefix,
            key_last4: row.key_last4,
            secret: StoredProviderSecretEnvelopeState::Complete(StoredProviderSecretEnvelope::new(
                StoredSecretEnvelope::new(
                    row.secret_ciphertext,
                    row.secret_nonce,
                    row.secret_format_version,
                    row.secret_key_fingerprint,
                ),
                row.secret_hmac,
            )),
            is_enabled: row.is_enabled,
        })
    }
}

#[derive(QueryableByName)]
struct PhysicalModelRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = Text)]
    public_name: String,
    #[diesel(sql_type = Text)]
    upstream_model_name: String,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = Text)]
    source_selection_mode: String,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    current_rate_card_id: Option<i64>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Bool)]
    direct_access_enabled: bool,
}
impl From<PhysicalModelRow> for PhysicalModelSnapshot {
    fn from(row: PhysicalModelRow) -> Self {
        Self {
            id: row.id,
            provider_id: row.provider_id,
            current_version_id: row.current_version_id,
            public_name: row.public_name,
            upstream_model_name: row.upstream_model_name,
            model_kind: row.model_kind,
            source_selection_mode: row.source_selection_mode,
            billing_mode: row.billing_mode,
            current_rate_card_id: row.current_rate_card_id,
            is_enabled: row.is_enabled,
            direct_access_enabled: row.direct_access_enabled,
        }
    }
}

#[derive(QueryableByName)]
struct ModelSourceBindingRow {
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = BigInt)]
    model_version_id: i64,
    #[diesel(sql_type = BigInt)]
    source_id: i64,
    #[diesel(sql_type = Bool)]
    is_default: bool,
}
impl From<ModelSourceBindingRow> for ModelSourceBindingSnapshot {
    fn from(row: ModelSourceBindingRow) -> Self {
        Self {
            model_id: row.model_id,
            model_version_id: row.model_version_id,
            source_id: row.source_id,
            is_default: row.is_default,
        }
    }
}

#[derive(QueryableByName)]
struct LogicalModelRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    public_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = BigInt)]
    target_model_id: i64,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
}
impl From<LogicalModelRow> for LogicalModelSnapshot {
    fn from(row: LogicalModelRow) -> Self {
        Self {
            id: row.id,
            public_name: row.public_name,
            description: row.description,
            model_kind: row.model_kind,
            target_model_id: row.target_model_id,
            is_enabled: row.is_enabled,
        }
    }
}

#[derive(QueryableByName)]
struct RequestPatchVariantRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    source_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    suffix: Option<String>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Bool)]
    expose_in_models: bool,
    #[diesel(sql_type = Integer)]
    rules_schema_version: i32,
    #[diesel(sql_type = Text)]
    rules_payload: String,
    #[diesel(sql_type = Binary)]
    payload_hash: Vec<u8>,
}
impl TryFrom<RequestPatchVariantRow> for RequestPatchVariantSnapshot {
    type Error = ConfigurationSnapshotError;
    fn try_from(row: RequestPatchVariantRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            source_id: row.source_id,
            model_id: row.model_id,
            suffix: row.suffix,
            is_enabled: row.is_enabled,
            expose_in_models: row.expose_in_models,
            rules_schema_version: row.rules_schema_version,
            rules_payload: row.rules_payload,
            payload_hash: digest(row.payload_hash, "Patch payload hash")?,
        })
    }
}

#[derive(QueryableByName)]
struct RateCardRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name_key: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    archived_at: Option<i64>,
}
impl From<RateCardRow> for RateCardSnapshot {
    fn from(row: RateCardRow) -> Self {
        Self {
            id: row.id,
            name_key: row.name_key,
            name: row.name,
            description: row.description,
            model_kind: row.model_kind,
            currency_code: row.currency_code,
            archived_at: row.archived_at,
        }
    }
}

#[derive(QueryableByName)]
struct RateCardVersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    version_no: i64,
    #[diesel(sql_type = BigInt)]
    effective_from: i64,
    #[diesel(sql_type = Integer)]
    pricing_schema_version: i32,
    #[diesel(sql_type = Text)]
    pricing_payload: String,
    #[diesel(sql_type = Binary)]
    payload_hash: Vec<u8>,
}
impl TryFrom<RateCardVersionRow> for RateCardVersionSnapshot {
    type Error = ConfigurationSnapshotError;
    fn try_from(row: RateCardVersionRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            rate_card_id: row.rate_card_id,
            version_no: row.version_no,
            effective_from: row.effective_from,
            pricing_schema_version: row.pricing_schema_version,
            pricing_payload: row.pricing_payload,
            payload_hash: digest(row.payload_hash, "Pricing payload hash")?,
        })
    }
}

#[derive(QueryableByName)]
struct PricingAdjustmentRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    factor_ppm: i64,
    #[diesel(sql_type = BigInt)]
    starts_at: i64,
    #[diesel(sql_type = BigInt)]
    ends_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    stopped_at: Option<i64>,
}
impl From<PricingAdjustmentRow> for PricingAdjustmentSnapshot {
    fn from(row: PricingAdjustmentRow) -> Self {
        Self {
            id: row.id,
            model_id: row.model_id,
            name: row.name,
            description: row.description,
            factor_ppm: row.factor_ppm,
            starts_at: row.starts_at,
            ends_at: row.ends_at,
            stopped_at: row.stopped_at,
        }
    }
}

#[derive(QueryableByName)]
struct DownstreamApiKeyRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    credential_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    api_key_hash: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    key_prefix: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    key_last4: Option<String>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Integer>)]
    secret_format_version: Option<i32>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    account_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    account_status: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    balance_account_id: Option<i64>,
}

fn select_downstream_keys(
    rows: Vec<DownstreamApiKeyRow>,
    export_now: i64,
) -> Result<
    (Vec<DownstreamApiKeySnapshot>, DownstreamKeySelectionSummary),
    ConfigurationSnapshotError,
> {
    let mut selected = Vec::new();
    let mut summary = DownstreamKeySelectionSummary::default();
    for row in rows {
        summary.total = increment(summary.total)?;
        if row.deleted_at.is_some() {
            summary.skipped_deleted = increment(summary.skipped_deleted)?;
            continue;
        }
        if !row.is_enabled {
            summary.skipped_disabled = increment(summary.skipped_disabled)?;
            continue;
        }
        if row
            .expires_at
            .is_some_and(|expires_at| expires_at <= export_now)
        {
            summary.skipped_expired = increment(summary.skipped_expired)?;
            continue;
        }
        let secret = StoredSecretEnvelopeState::classify(
            row.secret_ciphertext,
            row.secret_nonce,
            row.secret_format_version,
            row.secret_key_fingerprint,
        );
        let valid = row.credential_id.is_some()
            && row.api_key_hash.as_deref().is_some_and(is_lower_hex_64)
            && row
                .key_prefix
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            && row
                .key_last4
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            && row
                .account_currency
                .as_deref()
                .is_some_and(|value| matches!(value, "CNY" | "USD"))
            && row.account_status.as_deref() == Some("OPEN")
            && row.account_id.is_some()
            && row.account_id == row.balance_account_id
            && !matches!(secret, StoredSecretEnvelopeState::Incomplete);
        if !valid {
            summary.skipped_invalid_credential = increment(summary.skipped_invalid_credential)?;
            continue;
        }
        selected.push(DownstreamApiKeySnapshot {
            id: row.id,
            credential_id: row.credential_id.expect("validated credential ID"),
            api_key_hash: row.api_key_hash.expect("validated verifier"),
            key_prefix: row.key_prefix.expect("validated prefix"),
            key_last4: row.key_last4.expect("validated last4"),
            name: row.name,
            description: row.description,
            expires_at: row.expires_at,
            account_currency: row.account_currency.expect("validated account currency"),
            secret,
        });
        summary.included = increment(summary.included)?;
    }
    Ok((selected, summary))
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}
fn digest(bytes: Vec<u8>, field: &'static str) -> Result<[u8; 32], ConfigurationSnapshotError> {
    bytes.try_into().map_err(|_| integrity(field))
}
fn unique_ids(
    table: &'static str,
    ids: impl IntoIterator<Item = i64>,
) -> Result<BTreeSet<i64>, ConfigurationSnapshotError> {
    let mut values = BTreeSet::new();
    for id in ids {
        if id <= 0 || !values.insert(id) {
            return Err(integrity(table));
        }
    }
    Ok(values)
}
fn require_parent(
    field: &'static str,
    id: i64,
    parents: &BTreeSet<i64>,
) -> Result<(), ConfigurationSnapshotError> {
    if !parents.contains(&id) {
        return Err(integrity(field));
    }
    Ok(())
}
fn checked_len(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
fn add_count(current: u64, value: usize) -> Result<u64, ConfigurationSnapshotError> {
    current
        .checked_add(
            u64::try_from(value).map_err(|_| ConfigurationSnapshotError::TooManyRows("payload"))?,
        )
        .ok_or(ConfigurationSnapshotError::TooManyRows("payload"))
}
fn parse_model_kind(value: &str) -> Result<ModelKind, ConfigurationSnapshotError> {
    match value {
        "CHAT" => Ok(ModelKind::Chat),
        "EMBEDDING" => Ok(ModelKind::Embedding),
        "RERANK" => Ok(ModelKind::Rerank),
        _ => Err(integrity("Rate Card Model kind is invalid")),
    }
}
fn increment(value: u64) -> Result<u64, ConfigurationSnapshotError> {
    value
        .checked_add(1)
        .ok_or(ConfigurationSnapshotError::TooManyRows("api_key"))
}
fn check_row_count(table: &'static str, count: usize) -> Result<(), ConfigurationSnapshotError> {
    if count > MAX_RESOURCE_ITEMS {
        Err(ConfigurationSnapshotError::TooManyRows(table))
    } else {
        Ok(())
    }
}
fn db_error(operation: &'static str, error: diesel::result::Error) -> ConfigurationSnapshotError {
    ConfigurationSnapshotError::Persistence(PersistenceError::DatabaseFatal(Some(format!(
        "Portable Config {operation} failed: {error}"
    ))))
}
fn integrity(reason: &'static str) -> ConfigurationSnapshotError {
    ConfigurationSnapshotError::Integrity(reason)
}

#[derive(Debug, Error)]
pub enum ConfigurationSnapshotError {
    #[error("Portable Config snapshot timestamp is invalid")]
    InvalidExportTime,
    #[error("Portable Config snapshot table {0} exceeds the item bound")]
    TooManyRows(&'static str),
    #[error("Portable Config snapshot graph is invalid: {0}")]
    Integrity(&'static str),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for ConfigurationSnapshotError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

#[derive(Clone, Default)]
struct SnapshotBarrierHook {
    reached: Option<Arc<Notify>>,
    resume: Option<Arc<Notify>>,
}
impl SnapshotBarrierHook {
    async fn pause(&self) {
        if let (Some(reached), Some(resume)) = (&self.reached, &self.resume) {
            reached.notify_one();
            resume.notified().await;
        }
    }
}

#[cfg(test)]
pub struct SnapshotTestBarrier {
    reached: Arc<Notify>,
    resume: Arc<Notify>,
}
#[cfg(test)]
impl SnapshotTestBarrier {
    pub fn new() -> Self {
        Self {
            reached: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
        }
    }
    fn hook(&self) -> SnapshotBarrierHook {
        SnapshotBarrierHook {
            reached: Some(Arc::clone(&self.reached)),
            resume: Some(Arc::clone(&self.resume)),
        }
    }
    pub async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }
    pub fn resume(&self) {
        self.resume.notify_one();
    }
}
