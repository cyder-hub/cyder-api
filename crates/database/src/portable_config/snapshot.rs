//! One-transaction read adapter for the current Portable Config graph.
//!
//! The types in this module are deliberately persistence-only.  They retain
//! current-schema IDs and encrypted envelopes so the service layer can build a
//! V1 aggregate, but they do not implement `Serialize` and must not be used as
//! Manager API DTOs or as wire resources.

use std::{collections::HashSet, sync::Arc};

use cyder_domain::portable_config::MAX_MANIFEST_COUNT;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Bool, Integer, Nullable, SmallInt, Text},
};
use diesel_async::AsyncConnection;
use thiserror::Error;
use tokio::sync::Notify;

use crate::{
    StoredProviderSecretEnvelopeState, StoredSecretEnvelopeState,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

macro_rules! load_rows {
    ($conn:expr, $sql:expr, $row:ty, $table:expr) => {{
        let rows = diesel_async::RunQueryDsl::load::<$row>(diesel::sql_query($sql), &mut *$conn)
            .await
            .map_err(|error| db_error(concat!("load ", $table), error))?;
        check_row_count($table, rows.len())?;
        Ok::<Vec<$row>, ConfigurationSnapshotError>(rows)
    }};
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderSnapshot {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub provider_api_key_mode: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSnapshot {
    pub id: i64,
    pub provider_id: i64,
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
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProviderApiKeySnapshot {
    pub id: i64,
    pub provider_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret: StoredProviderSecretEnvelopeState,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl std::fmt::Debug for ProviderApiKeySnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderApiKeySnapshot")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("description", &self.description)
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("secret", &"<redacted>")
            .field("is_enabled", &self.is_enabled)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalModelSnapshot {
    pub id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: String,
    pub source_selection_mode: String,
    pub billing_mode: String,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSourceBindingSnapshot {
    pub model_id: i64,
    pub source_id: i64,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalModelSnapshot {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchVariantSnapshot {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestPatchRuleSnapshot {
    pub id: i64,
    pub variant_id: i64,
    pub placement: String,
    pub target: String,
    pub operation: String,
    pub value_json: Option<String>,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardSnapshot {
    pub id: i64,
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: String,
    pub currency_code: String,
    pub state: String,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardVersionSnapshot {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_number: i64,
    pub state: String,
    pub revision: i64,
    pub effective_from: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPriceBandSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub min_total_input_tokens: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPriceItemSnapshot {
    pub id: i64,
    pub price_band_id: i64,
    pub meter: String,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardTimeWindowSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRateCardBindingSnapshot {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromotionSnapshot {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub scope: String,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub multiplier_ppm: i64,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub revision: i64,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct DownstreamApiKeySnapshot {
    pub id: i64,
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
            .field("api_key_hash", &"<redacted>")
            .field("key_prefix", &"<redacted>")
            .field("key_last4", &"<redacted>")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("expires_at", &self.expires_at)
            .field("account_currency", &self.account_currency)
            .field("secret", &"<redacted>")
            .finish()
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
    pub source_selections: u64,
    pub logical_models: u64,
    pub patch_variants: u64,
    pub patch_rules: u64,
    pub rate_cards: u64,
    pub rate_versions: u64,
    pub price_bands: u64,
    pub price_items: u64,
    pub time_windows: u64,
    pub model_bindings: u64,
    pub promotions: u64,
    pub api_keys: u64,
}

impl SnapshotExportCounts {
    pub fn total(&self) -> u64 {
        [
            self.providers,
            self.sources,
            self.provider_credentials,
            self.physical_models,
            self.source_selections,
            self.logical_models,
            self.patch_variants,
            self.patch_rules,
            self.rate_cards,
            self.rate_versions,
            self.price_bands,
            self.price_items,
            self.time_windows,
            self.model_bindings,
            self.promotions,
            self.api_keys,
        ]
        .into_iter()
        .try_fold(0_u64, u64::checked_add)
        .expect("portable config snapshot count total must fit u64")
    }
}

pub struct PortableConfigSnapshot {
    pub providers: Vec<ProviderSnapshot>,
    pub sources: Vec<SourceSnapshot>,
    pub provider_credentials: Vec<ProviderApiKeySnapshot>,
    pub physical_models: Vec<PhysicalModelSnapshot>,
    pub source_selections: Vec<ModelSourceBindingSnapshot>,
    pub logical_models: Vec<LogicalModelSnapshot>,
    pub patch_variants: Vec<RequestPatchVariantSnapshot>,
    pub patch_rules: Vec<RequestPatchRuleSnapshot>,
    pub rate_cards: Vec<RateCardSnapshot>,
    pub rate_versions: Vec<RateCardVersionSnapshot>,
    pub price_bands: Vec<RateCardPriceBandSnapshot>,
    pub price_items: Vec<RateCardPriceItemSnapshot>,
    pub time_windows: Vec<RateCardTimeWindowSnapshot>,
    pub model_bindings: Vec<ModelRateCardBindingSnapshot>,
    pub promotions: Vec<PromotionSnapshot>,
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
        SnapshotExportCounts {
            providers: checked_len(self.providers.len()),
            sources: checked_len(self.sources.len()),
            provider_credentials: checked_len(self.provider_credentials.len()),
            physical_models: checked_len(self.physical_models.len()),
            source_selections: checked_len(self.source_selections.len()),
            logical_models: checked_len(self.logical_models.len()),
            patch_variants: checked_len(self.patch_variants.len()),
            patch_rules: checked_len(self.patch_rules.len()),
            rate_cards: checked_len(self.rate_cards.len()),
            rate_versions: checked_len(self.rate_versions.len()),
            price_bands: checked_len(self.price_bands.len()),
            price_items: checked_len(self.price_items.len()),
            time_windows: checked_len(self.time_windows.len()),
            model_bindings: checked_len(self.model_bindings.len()),
            promotions: checked_len(self.promotions.len()),
            api_keys: checked_len(self.downstream_api_keys.len()),
        }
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

                            let providers = load_rows!(
                                conn,
                                "SELECT id, provider_key, name, is_enabled,
                                    CAST(provider_api_key_mode AS TEXT) AS provider_api_key_mode,
                                    created_at, updated_at
                                 FROM provider
                                 WHERE deleted_at IS NULL
                                 ORDER BY provider_key, id",
                                ProviderRow,
                                "provider"
                            )?;
                            barrier.pause().await;
                            let sources = load_rows!(
                                conn,
                                "SELECT id, provider_id,
                                    CAST(profile_type AS TEXT) AS profile_type,
                                    CAST(reported_cost_profile AS TEXT) AS reported_cost_profile,
                                    base_url, use_proxy, chat_completions_enabled,
                                    chat_completions_path_override, embeddings_enabled,
                                    embeddings_path_override, rerank_enabled,
                                    rerank_path_override, is_enabled, is_default,
                                    created_at, updated_at
                                 FROM upstream_source
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                       SELECT 1 FROM provider AS parent
                                       WHERE parent.id = upstream_source.provider_id
                                         AND parent.deleted_at IS NULL
                                   )
                                 ORDER BY provider_id, id",
                                SourceRow,
                                "upstream_source"
                            )?;
                            let provider_credentials = load_rows!(
                                conn,
                                "SELECT id, provider_id, description, key_prefix, key_last4,
                                    secret_ciphertext, secret_nonce, secret_format_version,
                                    secret_key_fingerprint, secret_hmac, is_enabled,
                                    created_at, updated_at
                                 FROM provider_api_key
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                       SELECT 1 FROM provider AS parent
                                       WHERE parent.id = provider_api_key.provider_id
                                         AND parent.deleted_at IS NULL
                                   )
                                 ORDER BY provider_id, key_prefix, id",
                                ProviderApiKeyRow,
                                "provider_api_key"
                            )?;
                            let physical_models = load_rows!(
                                conn,
                                "SELECT id, provider_id, model_name, real_model_name,
                                    CAST(model_kind AS TEXT) AS model_kind,
                                    source_selection_mode,
                                    CAST(billing_mode AS TEXT) AS billing_mode,
                                    is_enabled, is_direct_access_enabled, created_at, updated_at
                                 FROM model
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                       SELECT 1 FROM provider AS parent
                                       WHERE parent.id = model.provider_id
                                         AND parent.deleted_at IS NULL
                                   )
                                 ORDER BY provider_id, model_name, id",
                                PhysicalModelRow,
                                "model"
                            )?;
                            let source_selections = load_rows!(
                                conn,
                                "SELECT model_id, source_id, is_default, created_at, updated_at
                                 FROM model_source_binding
                                 WHERE EXISTS (
                                     SELECT 1
                                     FROM model AS selected_model
                                     JOIN provider AS model_provider
                                       ON model_provider.id = selected_model.provider_id
                                     WHERE selected_model.id = model_source_binding.model_id
                                       AND selected_model.deleted_at IS NULL
                                       AND model_provider.deleted_at IS NULL
                                 )
                                   AND EXISTS (
                                     SELECT 1
                                     FROM upstream_source AS selected_source
                                     JOIN provider AS source_provider
                                       ON source_provider.id = selected_source.provider_id
                                     WHERE selected_source.id = model_source_binding.source_id
                                       AND selected_source.deleted_at IS NULL
                                       AND source_provider.deleted_at IS NULL
                                 )
                                 ORDER BY model_id, source_id",
                                ModelSourceBindingRow,
                                "model_source_binding"
                            )?;
                            let logical_models = load_rows!(
                                conn,
                                "SELECT id, name, description,
                                    CAST(model_kind AS TEXT) AS model_kind,
                                    target_model_id, is_enabled, revision, created_at, updated_at
                                 FROM logical_model
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                     SELECT 1
                                     FROM model AS target
                                     JOIN provider AS target_provider
                                       ON target_provider.id = target.provider_id
                                     WHERE target.id = logical_model.target_model_id
                                       AND target.deleted_at IS NULL
                                       AND target_provider.deleted_at IS NULL
                                   )
                                 ORDER BY name, id",
                                LogicalModelRow,
                                "logical_model"
                            )?;
                            let patch_variants = load_rows!(
                                conn,
                                "SELECT id, source_id, model_id, suffix, enabled,
                                    expose_in_models, created_at, updated_at
                                 FROM request_patch_variant
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                     SELECT 1
                                     FROM upstream_source AS selected_source
                                     JOIN provider AS source_provider
                                       ON source_provider.id = selected_source.provider_id
                                     WHERE selected_source.id = request_patch_variant.source_id
                                       AND selected_source.deleted_at IS NULL
                                       AND source_provider.deleted_at IS NULL
                                   )
                                   AND (
                                     model_id IS NULL OR EXISTS (
                                       SELECT 1
                                       FROM model AS selected_model
                                       JOIN provider AS model_provider
                                         ON model_provider.id = selected_model.provider_id
                                       WHERE selected_model.id = request_patch_variant.model_id
                                         AND selected_model.deleted_at IS NULL
                                         AND model_provider.deleted_at IS NULL
                                     )
                                   )
                                 ORDER BY source_id, model_id, suffix, id",
                                RequestPatchVariantRow,
                                "request_patch_variant"
                            )?;
                            let patch_rules = load_rows!(
                                conn,
                                "SELECT id, variant_id, placement, target, operation,
                                    value_json, description, created_at, updated_at
                                 FROM request_patch_rule
                                 WHERE deleted_at IS NULL
                                   AND EXISTS (
                                     SELECT 1
                                     FROM request_patch_variant AS selected_variant
                                     JOIN upstream_source AS selected_source
                                       ON selected_source.id = selected_variant.source_id
                                     JOIN provider AS source_provider
                                       ON source_provider.id = selected_source.provider_id
                                     LEFT JOIN model AS selected_model
                                       ON selected_model.id = selected_variant.model_id
                                     LEFT JOIN provider AS model_provider
                                       ON model_provider.id = selected_model.provider_id
                                     WHERE selected_variant.id = request_patch_rule.variant_id
                                       AND selected_variant.deleted_at IS NULL
                                       AND selected_source.deleted_at IS NULL
                                       AND source_provider.deleted_at IS NULL
                                       AND (
                                         selected_variant.model_id IS NULL OR (
                                           selected_model.deleted_at IS NULL
                                           AND model_provider.deleted_at IS NULL
                                         )
                                       )
                                   )
                                 ORDER BY variant_id, placement, target, id",
                                RequestPatchRuleRow,
                                "request_patch_rule"
                            )?;
                            let rate_cards = load_rows!(
                                conn,
                                "SELECT id, name, name_key, description,
                                    CAST(model_kind AS TEXT) AS model_kind, currency_code,
                                    state, revision, created_at, updated_at
                                 FROM rate_card
                                 ORDER BY name_key, id",
                                RateCardRow,
                                "rate_card"
                            )?;
                            let rate_versions = load_rows!(
                                conn,
                                "SELECT id, rate_card_id, version_number, state, revision,
                                    effective_from, created_at, updated_at
                                 FROM rate_card_version
                                 ORDER BY rate_card_id, version_number, id",
                                RateCardVersionRow,
                                "rate_card_version"
                            )?;
                            let price_bands = load_rows!(
                                conn,
                                "SELECT id, version_id, min_total_input_tokens,
                                    created_at, updated_at
                                 FROM rate_card_price_band
                                 ORDER BY version_id, min_total_input_tokens, id",
                                RateCardPriceBandRow,
                                "rate_card_price_band"
                            )?;
                            let price_items = load_rows!(
                                conn,
                                "SELECT id, price_band_id, meter, amount_picos,
                                    pricing_quantity, charge_trigger, created_at, updated_at
                                 FROM rate_card_price_item
                                 ORDER BY price_band_id, meter, id",
                                RateCardPriceItemRow,
                                "rate_card_price_item"
                            )?;
                            let time_windows = load_rows!(
                                conn,
                                "SELECT id, version_id, weekday, start_minute, end_minute,
                                    multiplier_ppm, created_at, updated_at
                                 FROM rate_card_tou_window
                                 ORDER BY version_id, weekday, start_minute, end_minute, id",
                                RateCardTimeWindowRow,
                                "rate_card_tou_window"
                            )?;
                            let model_bindings = load_rows!(
                                conn,
                                "SELECT model_id, rate_card_id, revision, created_at, updated_at
                                 FROM model_rate_card_binding
                                 WHERE EXISTS (
                                     SELECT 1
                                     FROM model AS selected_model
                                     JOIN provider AS model_provider
                                       ON model_provider.id = selected_model.provider_id
                                     WHERE selected_model.id = model_rate_card_binding.model_id
                                       AND selected_model.deleted_at IS NULL
                                       AND model_provider.deleted_at IS NULL
                                 )
                                 ORDER BY model_id, rate_card_id",
                                ModelRateCardBindingRow,
                                "model_rate_card_binding"
                            )?;
                            let promotions = load_rows!(
                                conn,
                                "SELECT id, name, description, scope, provider_id, model_id,
                                    multiplier_ppm, starts_at, ends_at, revision, cancelled_at,
                                    terminated_at, created_at, updated_at
                                 FROM promotion
                                 WHERE (
                                     scope = 'PROVIDER' AND EXISTS (
                                       SELECT 1 FROM provider AS target_provider
                                       WHERE target_provider.id = promotion.provider_id
                                         AND target_provider.deleted_at IS NULL
                                     )
                                   ) OR (
                                     scope = 'MODEL' AND EXISTS (
                                       SELECT 1
                                       FROM model AS target_model
                                       JOIN provider AS target_provider
                                         ON target_provider.id = target_model.provider_id
                                       WHERE target_model.id = promotion.model_id
                                         AND target_model.deleted_at IS NULL
                                         AND target_provider.deleted_at IS NULL
                                     )
                                   )
                                 ORDER BY scope, name, starts_at, id",
                                PromotionRow,
                                "promotion"
                            )?;
                            let downstream_keys = load_rows!(
                                conn,
                                "SELECT k.id, k.api_key_hash, k.key_prefix, k.key_last4,
                                    k.name, k.description, k.expires_at, k.is_enabled,
                                    k.deleted_at, k.secret_ciphertext, k.secret_nonce,
                                    k.secret_format_version, k.secret_key_fingerprint,
                                    CAST(c.currency AS TEXT) AS account_currency
                                 FROM api_key AS k
                                 LEFT JOIN credit_account AS c ON c.api_key_id = k.id
                                 ORDER BY k.api_key_hash, k.id",
                                DownstreamApiKeyRow,
                                "api_key"
                            )?;

                            PortableConfigSnapshot::from_rows(
                                providers,
                                sources,
                                provider_credentials,
                                physical_models,
                                source_selections,
                                logical_models,
                                patch_variants,
                                patch_rules,
                                rate_cards,
                                rate_versions,
                                price_bands,
                                price_items,
                                time_windows,
                                model_bindings,
                                promotions,
                                downstream_keys,
                                export_now,
                            )
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    fn from_rows(
        providers: Vec<ProviderRow>,
        sources: Vec<SourceRow>,
        provider_credentials: Vec<ProviderApiKeyRow>,
        physical_models: Vec<PhysicalModelRow>,
        source_selections: Vec<ModelSourceBindingRow>,
        logical_models: Vec<LogicalModelRow>,
        patch_variants: Vec<RequestPatchVariantRow>,
        patch_rules: Vec<RequestPatchRuleRow>,
        rate_cards: Vec<RateCardRow>,
        rate_versions: Vec<RateCardVersionRow>,
        price_bands: Vec<RateCardPriceBandRow>,
        price_items: Vec<RateCardPriceItemRow>,
        time_windows: Vec<RateCardTimeWindowRow>,
        model_bindings: Vec<ModelRateCardBindingRow>,
        promotions: Vec<PromotionRow>,
        downstream_keys: Vec<DownstreamApiKeyRow>,
        export_now: i64,
    ) -> Result<Self, ConfigurationSnapshotError> {
        let providers = providers.into_iter().map(Into::into).collect::<Vec<_>>();
        let sources = sources.into_iter().map(Into::into).collect::<Vec<_>>();
        let provider_credentials = provider_credentials
            .into_iter()
            .map(ProviderApiKeySnapshot::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let physical_models = physical_models
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let source_selections = source_selections
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let logical_models = logical_models
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let patch_variants = patch_variants
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let patch_rules = patch_rules.into_iter().map(Into::into).collect::<Vec<_>>();
        let rate_cards = rate_cards.into_iter().map(Into::into).collect::<Vec<_>>();
        let rate_versions = rate_versions
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let price_bands = price_bands.into_iter().map(Into::into).collect::<Vec<_>>();
        let price_items = price_items.into_iter().map(Into::into).collect::<Vec<_>>();
        let time_windows = time_windows.into_iter().map(Into::into).collect::<Vec<_>>();
        let model_bindings = model_bindings
            .into_iter()
            .map(Into::into)
            .collect::<Vec<_>>();
        let promotions = promotions.into_iter().map(Into::into).collect::<Vec<_>>();
        let (downstream_api_keys, downstream_key_selection) =
            select_downstream_keys(downstream_keys, export_now)?;
        let snapshot = Self {
            providers,
            sources,
            provider_credentials,
            physical_models,
            source_selections,
            logical_models,
            patch_variants,
            patch_rules,
            rate_cards,
            rate_versions,
            price_bands,
            price_items,
            time_windows,
            model_bindings,
            promotions,
            downstream_api_keys,
            downstream_key_selection,
        };
        snapshot.validate_integrity()?;
        Ok(snapshot)
    }

    fn validate_integrity(&self) -> Result<(), ConfigurationSnapshotError> {
        let provider_ids = unique_ids("provider", self.providers.iter().map(|row| row.id))?;
        let source_ids = unique_ids("upstream_source", self.sources.iter().map(|row| row.id))?;
        let credential_ids = unique_ids(
            "provider_api_key",
            self.provider_credentials.iter().map(|row| row.id),
        )?;
        let model_ids = unique_ids("model", self.physical_models.iter().map(|row| row.id))?;
        let logical_ids = unique_ids(
            "logical_model",
            self.logical_models.iter().map(|row| row.id),
        )?;
        let variant_ids = unique_ids(
            "request_patch_variant",
            self.patch_variants.iter().map(|row| row.id),
        )?;
        let rule_ids = unique_ids(
            "request_patch_rule",
            self.patch_rules.iter().map(|row| row.id),
        )?;
        let rate_card_ids = unique_ids("rate_card", self.rate_cards.iter().map(|row| row.id))?;
        let version_ids = unique_ids(
            "rate_card_version",
            self.rate_versions.iter().map(|row| row.id),
        )?;
        let band_ids = unique_ids(
            "rate_card_price_band",
            self.price_bands.iter().map(|row| row.id),
        )?;
        let item_ids = unique_ids(
            "rate_card_price_item",
            self.price_items.iter().map(|row| row.id),
        )?;
        let window_ids = unique_ids(
            "rate_card_tou_window",
            self.time_windows.iter().map(|row| row.id),
        )?;
        let promotion_ids = unique_ids("promotion", self.promotions.iter().map(|row| row.id))?;

        for row in &self.providers {
            require_positive_id("provider", row.id)?;
            require_nonnegative_timestamp("provider.created_at", row.created_at)?;
            require_nonnegative_timestamp("provider.updated_at", row.updated_at)?;
        }
        unique_business_key(
            "provider.provider_key",
            self.providers
                .iter()
                .filter(|row| row.is_enabled)
                .map(|row| row.provider_key.as_str()),
        )?;
        for row in &self.sources {
            require_parent("source.provider_id", row.provider_id, &provider_ids)?;
            require_positive_id("upstream_source", row.id)?;
        }
        for row in &self.provider_credentials {
            require_parent(
                "provider_api_key.provider_id",
                row.provider_id,
                &provider_ids,
            )?;
            require_positive_id("provider_api_key", row.id)?;
            if !matches!(row.secret, StoredProviderSecretEnvelopeState::Complete(_)) {
                return Err(integrity(
                    "provider API key has absent or incomplete secret envelope",
                ));
            }
        }
        unique_business_key(
            "model.provider_id/model_name",
            self.physical_models
                .iter()
                .filter(|row| row.is_enabled)
                .map(|row| format!("{}\u{1f}{}", row.provider_id, row.model_name)),
        )?;
        for row in &self.physical_models {
            require_parent("model.provider_id", row.provider_id, &provider_ids)?;
            require_positive_id("model", row.id)?;
        }
        for row in &self.source_selections {
            require_parent("model_source_binding.model_id", row.model_id, &model_ids)?;
            require_parent("model_source_binding.source_id", row.source_id, &source_ids)?;
        }
        unique_business_key(
            "logical_model.name",
            self.logical_models.iter().map(|row| row.name.as_str()),
        )?;
        for row in &self.logical_models {
            require_parent(
                "logical_model.target_model_id",
                row.target_model_id,
                &model_ids,
            )?;
            require_positive_id("logical_model", row.id)?;
        }
        let mut variant_keys = HashSet::new();
        for row in &self.patch_variants {
            require_parent(
                "request_patch_variant.source_id",
                row.source_id,
                &source_ids,
            )?;
            if let Some(model_id) = row.model_id {
                require_parent("request_patch_variant.model_id", model_id, &model_ids)?;
            }
            if !variant_keys.insert((row.source_id, row.model_id, row.suffix.clone())) {
                return Err(integrity("duplicate request patch variant business key"));
            }
        }
        for row in &self.patch_rules {
            require_parent(
                "request_patch_rule.variant_id",
                row.variant_id,
                &variant_ids,
            )?;
            require_positive_id("request_patch_rule", row.id)?;
        }
        unique_business_key(
            "rate_card.name_key",
            self.rate_cards.iter().map(|row| row.name_key.as_str()),
        )?;
        for row in &self.rate_cards {
            require_positive_id("rate_card", row.id)?;
            require_nonnegative_timestamp("rate_card.created_at", row.created_at)?;
            require_nonnegative_timestamp("rate_card.updated_at", row.updated_at)?;
        }
        for row in &self.rate_versions {
            require_parent(
                "rate_card_version.rate_card_id",
                row.rate_card_id,
                &rate_card_ids,
            )?;
            require_positive_id("rate_card_version", row.id)?;
        }
        for row in &self.price_bands {
            require_parent(
                "rate_card_price_band.version_id",
                row.version_id,
                &version_ids,
            )?;
            require_positive_id("rate_card_price_band", row.id)?;
        }
        for row in &self.price_items {
            require_parent(
                "rate_card_price_item.price_band_id",
                row.price_band_id,
                &band_ids,
            )?;
            require_positive_id("rate_card_price_item", row.id)?;
        }
        for row in &self.time_windows {
            require_parent(
                "rate_card_tou_window.version_id",
                row.version_id,
                &version_ids,
            )?;
            require_positive_id("rate_card_tou_window", row.id)?;
        }
        for row in &self.model_bindings {
            require_parent("model_rate_card_binding.model_id", row.model_id, &model_ids)?;
            require_parent(
                "model_rate_card_binding.rate_card_id",
                row.rate_card_id,
                &rate_card_ids,
            )?;
        }
        for row in &self.promotions {
            require_positive_id("promotion", row.id)?;
            match (row.scope.as_str(), row.provider_id, row.model_id) {
                ("PROVIDER", Some(provider_id), None) => {
                    require_parent("promotion.provider_id", provider_id, &provider_ids)?;
                }
                ("MODEL", None, Some(model_id)) => {
                    require_parent("promotion.model_id", model_id, &model_ids)?;
                }
                _ => return Err(integrity("promotion scope/target shape is invalid")),
            }
        }
        let _ = (
            credential_ids,
            logical_ids,
            rule_ids,
            item_ids,
            window_ids,
            promotion_ids,
        );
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
    provider_api_key_mode: String,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct SourceRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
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
    #[diesel(sql_type = Bool)]
    is_default: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct ProviderApiKeyRow {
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
    #[diesel(sql_type = Nullable<Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Integer>)]
    secret_format_version: Option<i32>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_hmac: Option<String>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct PhysicalModelRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    real_model_name: Option<String>,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = Text)]
    source_selection_mode: String,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Bool)]
    is_direct_access_enabled: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct ModelSourceBindingRow {
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = BigInt)]
    source_id: i64,
    #[diesel(sql_type = Bool)]
    is_default: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct LogicalModelRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = BigInt)]
    target_model_id: i64,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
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
    enabled: bool,
    #[diesel(sql_type = Bool)]
    expose_in_models: bool,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RequestPatchRuleRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    variant_id: i64,
    #[diesel(sql_type = Text)]
    placement: String,
    #[diesel(sql_type = Text)]
    target: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Nullable<Text>)]
    value_json: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateCardRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Text)]
    name_key: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    model_kind: String,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = Text)]
    state: String,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateCardVersionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    version_number: i64,
    #[diesel(sql_type = Text)]
    state: String,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    effective_from: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateCardPriceBandRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = BigInt)]
    min_total_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateCardPriceItemRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    price_band_id: i64,
    #[diesel(sql_type = Text)]
    meter: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    pricing_quantity: i64,
    #[diesel(sql_type = Nullable<Text>)]
    charge_trigger: Option<String>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct RateCardTimeWindowRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    version_id: i64,
    #[diesel(sql_type = SmallInt)]
    weekday: i16,
    #[diesel(sql_type = SmallInt)]
    start_minute: i16,
    #[diesel(sql_type = SmallInt)]
    end_minute: i16,
    #[diesel(sql_type = BigInt)]
    multiplier_ppm: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct ModelRateCardBindingRow {
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = BigInt)]
    rate_card_id: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct PromotionRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    scope: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    provider_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    model_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    multiplier_ppm: i64,
    #[diesel(sql_type = BigInt)]
    starts_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    ends_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    cancelled_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    terminated_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

#[derive(QueryableByName)]
struct DownstreamApiKeyRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    api_key_hash: String,
    #[diesel(sql_type = Text)]
    key_prefix: String,
    #[diesel(sql_type = Text)]
    key_last4: String,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    deleted_at: Option<i64>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Integer>)]
    secret_format_version: Option<i32>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency: Option<String>,
}

impl From<ProviderRow> for ProviderSnapshot {
    fn from(row: ProviderRow) -> Self {
        Self {
            id: row.id,
            provider_key: row.provider_key,
            name: row.name,
            is_enabled: row.is_enabled,
            provider_api_key_mode: row.provider_api_key_mode,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<SourceRow> for SourceSnapshot {
    fn from(row: SourceRow) -> Self {
        Self {
            id: row.id,
            provider_id: row.provider_id,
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
            is_default: row.is_default,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl TryFrom<ProviderApiKeyRow> for ProviderApiKeySnapshot {
    type Error = ConfigurationSnapshotError;

    fn try_from(row: ProviderApiKeyRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: row.id,
            provider_id: row.provider_id,
            description: row.description,
            key_prefix: row.key_prefix,
            key_last4: row.key_last4,
            secret: StoredProviderSecretEnvelopeState::classify(
                row.secret_ciphertext,
                row.secret_nonce,
                row.secret_format_version,
                row.secret_key_fingerprint,
                row.secret_hmac,
            ),
            is_enabled: row.is_enabled,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

impl From<PhysicalModelRow> for PhysicalModelSnapshot {
    fn from(row: PhysicalModelRow) -> Self {
        Self {
            id: row.id,
            provider_id: row.provider_id,
            model_name: row.model_name,
            real_model_name: row.real_model_name,
            model_kind: row.model_kind,
            source_selection_mode: row.source_selection_mode,
            billing_mode: row.billing_mode,
            is_enabled: row.is_enabled,
            is_direct_access_enabled: row.is_direct_access_enabled,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<ModelSourceBindingRow> for ModelSourceBindingSnapshot {
    fn from(row: ModelSourceBindingRow) -> Self {
        Self {
            model_id: row.model_id,
            source_id: row.source_id,
            is_default: row.is_default,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<LogicalModelRow> for LogicalModelSnapshot {
    fn from(row: LogicalModelRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            description: row.description,
            model_kind: row.model_kind,
            target_model_id: row.target_model_id,
            is_enabled: row.is_enabled,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RequestPatchVariantRow> for RequestPatchVariantSnapshot {
    fn from(row: RequestPatchVariantRow) -> Self {
        Self {
            id: row.id,
            source_id: row.source_id,
            model_id: row.model_id,
            suffix: row.suffix,
            is_enabled: row.enabled,
            expose_in_models: row.expose_in_models,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RequestPatchRuleRow> for RequestPatchRuleSnapshot {
    fn from(row: RequestPatchRuleRow) -> Self {
        Self {
            id: row.id,
            variant_id: row.variant_id,
            placement: row.placement,
            target: row.target,
            operation: row.operation,
            value_json: row.value_json,
            description: row.description,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RateCardRow> for RateCardSnapshot {
    fn from(row: RateCardRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            name_key: row.name_key,
            description: row.description,
            model_kind: row.model_kind,
            currency_code: row.currency_code,
            state: row.state,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RateCardVersionRow> for RateCardVersionSnapshot {
    fn from(row: RateCardVersionRow) -> Self {
        Self {
            id: row.id,
            rate_card_id: row.rate_card_id,
            version_number: row.version_number,
            state: row.state,
            revision: row.revision,
            effective_from: row.effective_from,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RateCardPriceBandRow> for RateCardPriceBandSnapshot {
    fn from(row: RateCardPriceBandRow) -> Self {
        Self {
            id: row.id,
            version_id: row.version_id,
            min_total_input_tokens: row.min_total_input_tokens,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RateCardPriceItemRow> for RateCardPriceItemSnapshot {
    fn from(row: RateCardPriceItemRow) -> Self {
        Self {
            id: row.id,
            price_band_id: row.price_band_id,
            meter: row.meter,
            amount_picos: row.amount_picos,
            pricing_quantity: row.pricing_quantity,
            charge_trigger: row.charge_trigger,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<RateCardTimeWindowRow> for RateCardTimeWindowSnapshot {
    fn from(row: RateCardTimeWindowRow) -> Self {
        Self {
            id: row.id,
            version_id: row.version_id,
            weekday: row.weekday,
            start_minute: row.start_minute,
            end_minute: row.end_minute,
            multiplier_ppm: row.multiplier_ppm,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<ModelRateCardBindingRow> for ModelRateCardBindingSnapshot {
    fn from(row: ModelRateCardBindingRow) -> Self {
        Self {
            model_id: row.model_id,
            rate_card_id: row.rate_card_id,
            revision: row.revision,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

impl From<PromotionRow> for PromotionSnapshot {
    fn from(row: PromotionRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            description: row.description,
            scope: row.scope,
            provider_id: row.provider_id,
            model_id: row.model_id,
            multiplier_ppm: row.multiplier_ppm,
            starts_at: row.starts_at,
            ends_at: row.ends_at,
            revision: row.revision,
            cancelled_at: row.cancelled_at,
            terminated_at: row.terminated_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

fn select_downstream_keys(
    rows: Vec<DownstreamApiKeyRow>,
    export_now: i64,
) -> Result<
    (Vec<DownstreamApiKeySnapshot>, DownstreamKeySelectionSummary),
    ConfigurationSnapshotError,
> {
    let mut summary = DownstreamKeySelectionSummary {
        total: checked_len(rows.len()),
        ..DownstreamKeySelectionSummary::default()
    };
    let mut selected = Vec::new();
    selected.reserve(rows.len());
    for row in rows {
        if row.deleted_at.is_some() {
            increment(&mut summary.skipped_deleted, "deleted key count")?;
            continue;
        }
        if !row.is_enabled {
            increment(&mut summary.skipped_disabled, "disabled key count")?;
            continue;
        }
        if row
            .expires_at
            .is_some_and(|expires_at| expires_at <= export_now)
        {
            increment(&mut summary.skipped_expired, "expired key count")?;
            continue;
        }

        let Some(account_currency) = row.account_currency else {
            increment(
                &mut summary.skipped_invalid_credential,
                "missing account currency count",
            )?;
            continue;
        };
        if !matches!(account_currency.as_str(), "CNY" | "USD") {
            increment(
                &mut summary.skipped_invalid_credential,
                "invalid account currency count",
            )?;
            continue;
        }

        let secret = StoredSecretEnvelopeState::classify(
            row.secret_ciphertext,
            row.secret_nonce,
            row.secret_format_version,
            row.secret_key_fingerprint,
        );
        let verifier_valid = is_sha256_verifier(&row.api_key_hash);
        let reveal_available = matches!(secret, StoredSecretEnvelopeState::Complete(_));
        if !verifier_valid && !reveal_available {
            increment(
                &mut summary.skipped_invalid_credential,
                "invalid credential count",
            )?;
            continue;
        }
        if !reveal_available && (row.key_prefix.is_empty() || row.key_last4.is_empty()) {
            increment(
                &mut summary.skipped_invalid_credential,
                "invalid verifier hint count",
            )?;
            continue;
        }
        selected.push(DownstreamApiKeySnapshot {
            id: row.id,
            api_key_hash: row.api_key_hash,
            key_prefix: row.key_prefix,
            key_last4: row.key_last4,
            name: row.name,
            description: row.description,
            expires_at: row.expires_at,
            account_currency,
            secret,
        });
        increment(&mut summary.included, "included key count")?;
    }
    Ok((selected, summary))
}

fn is_sha256_verifier(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        && value == value.to_ascii_lowercase()
}

fn check_row_count(table: &str, count: usize) -> Result<(), ConfigurationSnapshotError> {
    if count > MAX_MANIFEST_COUNT {
        return Err(ConfigurationSnapshotError::TooManyRows {
            table: table.to_string(),
        });
    }
    Ok(())
}

fn checked_len(count: usize) -> u64 {
    u64::try_from(count).expect("portable config snapshot row count must fit u64")
}

fn increment(value: &mut u64, label: &str) -> Result<(), ConfigurationSnapshotError> {
    *value = value
        .checked_add(1)
        .ok_or_else(|| integrity(format!("{label} overflow")))?;
    Ok(())
}

fn unique_ids<I>(table: &str, values: I) -> Result<HashSet<i64>, ConfigurationSnapshotError>
where
    I: IntoIterator<Item = i64>,
{
    let mut ids = HashSet::new();
    for id in values {
        if !ids.insert(id) {
            return Err(integrity(format!("duplicate {table} id")));
        }
    }
    Ok(ids)
}

fn unique_business_key<I, T>(label: &str, values: I) -> Result<(), ConfigurationSnapshotError>
where
    I: IntoIterator<Item = T>,
    T: ToString,
{
    let mut values_seen = HashSet::new();
    for value in values {
        if !values_seen.insert(value.to_string()) {
            return Err(integrity(format!("duplicate {label} business key")));
        }
    }
    Ok(())
}

fn require_parent(
    field: &str,
    id: i64,
    parents: &HashSet<i64>,
) -> Result<(), ConfigurationSnapshotError> {
    if !parents.contains(&id) {
        return Err(integrity(format!(
            "{field} points to excluded or missing parent"
        )));
    }
    Ok(())
}

fn require_positive_id(field: &str, id: i64) -> Result<(), ConfigurationSnapshotError> {
    if id <= 0 {
        return Err(integrity(format!("{field} has a non-positive id")));
    }
    Ok(())
}

fn require_nonnegative_timestamp(
    field: &str,
    value: i64,
) -> Result<(), ConfigurationSnapshotError> {
    if value < 0 {
        return Err(integrity(format!("{field} has a negative timestamp")));
    }
    Ok(())
}

fn db_error(context: &str, error: diesel::result::Error) -> ConfigurationSnapshotError {
    ConfigurationSnapshotError::Persistence(PersistenceError::DatabaseFatal(Some(format!(
        "portable config snapshot {context} failed: {error}"
    ))))
}

fn integrity(message: impl Into<String>) -> ConfigurationSnapshotError {
    ConfigurationSnapshotError::Integrity(message.into())
}

#[derive(Debug, Error)]
pub enum ConfigurationSnapshotError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("portable config snapshot export time is negative")]
    InvalidExportTime,
    #[error("portable config snapshot table {table} exceeds the V1 row bound")]
    TooManyRows { table: String },
    #[error("portable config snapshot integrity check failed: {0}")]
    Integrity(String),
}

impl From<diesel::result::Error> for ConfigurationSnapshotError {
    fn from(error: diesel::result::Error) -> Self {
        db_error("transaction", error)
    }
}

#[derive(Clone, Default)]
struct SnapshotBarrierHook {
    reached: Option<Arc<Notify>>,
    release: Option<Arc<Notify>>,
}

impl SnapshotBarrierHook {
    async fn pause(&self) {
        if let (Some(reached), Some(release)) = (&self.reached, &self.release) {
            reached.notify_one();
            release.notified().await;
        }
    }
}

#[cfg(test)]
#[derive(Clone)]
pub struct SnapshotTestBarrier {
    reached: Arc<Notify>,
    release: Arc<Notify>,
}

#[cfg(test)]
impl SnapshotTestBarrier {
    pub fn new() -> Self {
        Self {
            reached: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
        }
    }

    pub async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    pub fn release(&self) {
        self.release.notify_one();
    }

    fn hook(&self) -> SnapshotBarrierHook {
        SnapshotBarrierHook {
            reached: Some(Arc::clone(&self.reached)),
            release: Some(Arc::clone(&self.release)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestDatabase;

    fn provider_credential_sql() -> String {
        format!(
            "INSERT INTO provider_api_key (
                id, provider_id, description, key_prefix, key_last4,
                secret_ciphertext, secret_nonce, secret_format_version,
                secret_key_fingerprint, secret_hmac, deleted_at, is_enabled,
                created_at, updated_at
             ) VALUES (
                201, 1, 'primary credential', 'sk-live', '1234',
                X'01', X'020202020202020202020202020202020202020202020202', 1, '{}', '{}', NULL, FALSE, 10, 11
             )",
            "a".repeat(64),
            "b".repeat(64)
        )
    }

    fn api_key_sql(
        id: i64,
        hash: &str,
        name: &str,
        enabled: bool,
        expires_at: Option<i64>,
        deleted_at: Option<i64>,
        secret: bool,
    ) -> String {
        let secret_columns = if secret {
            format!(
                "X'04', X'050505050505050505050505050505050505050505050505', 1, '{}'",
                "c".repeat(64)
            )
        } else {
            "NULL, NULL, NULL, NULL".to_string()
        };
        let expires = expires_at.map_or_else(|| "NULL".to_string(), |value| value.to_string());
        let deleted = deleted_at.map_or_else(|| "NULL".to_string(), |value| value.to_string());
        format!(
            "INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, description,
                default_action, is_enabled, expires_at, rate_limit_rpm,
                max_concurrent_requests, quota_daily_requests, quota_daily_tokens,
                quota_monthly_tokens, secret_ciphertext, secret_nonce,
                secret_format_version, secret_key_fingerprint, deleted_at,
                created_at, updated_at
             ) VALUES (
                {id}, '{hash}', 'cyder-', '000{id}', '{name}', 'canary description',
                'DENY', {enabled}, {expires}, 17, 19, 23, 29, 31,
                {secret_columns}, {deleted}, 1, 2
             )"
        )
    }

    async fn seed_snapshot_fixture(database: &TestDatabase) {
        let statements = [
            "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode) VALUES (1, 'provider-live', 'Provider Live', FALSE, NULL, 10, 11, 'RANDOM');",
            "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode) VALUES (2, 'provider-deleted', 'Provider Deleted', TRUE, 12, 10, 12, 'QUEUE');",
            "INSERT INTO upstream_source (
                id, provider_id, profile_type, reported_cost_profile, base_url,
                use_proxy, chat_completions_enabled, chat_completions_path_override,
                embeddings_enabled, embeddings_path_override, rerank_enabled,
                rerank_path_override, is_enabled, is_default, deleted_at,
                created_at, updated_at
             ) VALUES (
                101, 1, 'OPENAI_COMPATIBLE', 'OPENROUTER_USAGE_COST_USD',
                'https://provider.invalid/v1', TRUE, TRUE, '/chat', TRUE, '/embed',
                TRUE, '/rerank', FALSE, FALSE, NULL, 10, 11
             );",
            "INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled,
                is_direct_access_enabled, deleted_at, created_at, updated_at
             ) VALUES (
                301, 1, 'model-live', 'model-real', 'EMBEDDING', 'EXPLICIT',
                'METERED', FALSE, TRUE, NULL, 10, 12
             );",
            "INSERT INTO model_source_binding (model_id, source_id, is_default, created_at, updated_at) VALUES (301, 101, TRUE, 10, 11);",
            "INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id, is_enabled,
                revision, deleted_at, created_at, updated_at
             ) VALUES (401, 'logical-live', 'logical description', 'EMBEDDING', 301, TRUE, 7, NULL, 10, 12);",
            "INSERT INTO request_patch_variant (
                id, source_id, model_id, suffix, enabled, expose_in_models,
                deleted_at, created_at, updated_at
             ) VALUES (501, 101, 301, 'variant', FALSE, FALSE, NULL, 10, 11);",
            "INSERT INTO request_patch_rule (
                id, variant_id, placement, target, operation, value_json,
                description, deleted_at, created_at, updated_at
             ) VALUES (601, 501, 'BODY', 'temperature', 'SET', '{\"value\":1}', 'patch description', NULL, 10, 11);",
            "INSERT INTO rate_card (
                id, name, name_key, description, model_kind, currency_code,
                state, revision, created_at, updated_at
             ) VALUES (701, 'Archived card', 'archived-card', 'card description', 'EMBEDDING', 'USD', 'ARCHIVED', 8, 10, 12);",
            "INSERT INTO rate_card_version (
                id, rate_card_id, version_number, state, revision, effective_from,
                created_at, updated_at
             ) VALUES
                (801, 701, 1, 'DRAFT', 9, NULL, 10, 11),
                (802, 701, 2, 'PUBLISHED', 10, 123456, 10, 12);",
            "INSERT INTO rate_card_price_band (id, version_id, min_total_input_tokens, created_at, updated_at) VALUES (901, 802, 100, 10, 11);",
            "INSERT INTO rate_card_price_item (
                id, price_band_id, meter, amount_picos, pricing_quantity,
                charge_trigger, created_at, updated_at
             ) VALUES (902, 901, 'token.output', 1234, 1000, NULL, 10, 11);",
            "INSERT INTO rate_card_tou_window (
                id, version_id, weekday, start_minute, end_minute,
                multiplier_ppm, created_at, updated_at
             ) VALUES (903, 802, 2, 60, 120, 900000, 10, 11);",
            "INSERT INTO model_rate_card_binding (model_id, rate_card_id, revision, created_at, updated_at) VALUES (301, 701, 11, 10, 12);",
            "INSERT INTO promotion (
                id, name, description, scope, provider_id, model_id,
                multiplier_ppm, starts_at, ends_at, revision, cancelled_at,
                terminated_at, created_at, updated_at
             ) VALUES
                (1001, 'Provider promotion', 'provider promo', 'PROVIDER', 1, NULL, 900000, 100, 200, 1, NULL, NULL, 10, 11),
                (1002, 'Model promotion', 'model promo', 'MODEL', NULL, 301, 800000, 100, NULL, 2, NULL, NULL, 10, 12);",
        ];
        for statement in statements {
            database
                .execute_sqlite_batch(statement)
                .await
                .expect("snapshot fixture statement should insert");
        }
        database
            .execute_sqlite_batch(provider_credential_sql())
            .await
            .expect("provider credential fixture should insert");

        for statement in [
            api_key_sql(1101, &"a".repeat(64), "reveal", true, None, None, true),
            api_key_sql(1102, &"b".repeat(64), "verifier", true, None, None, false),
            api_key_sql(1103, &"d".repeat(64), "disabled", false, None, None, false),
            api_key_sql(
                1104,
                &"e".repeat(64),
                "expired",
                true,
                Some(100),
                None,
                false,
            ),
            api_key_sql(
                1105,
                &"f".repeat(64),
                "deleted",
                true,
                None,
                Some(100),
                false,
            ),
            api_key_sql(1106, "invalid-hash", "invalid", true, None, None, false),
        ] {
            database
                .execute_sqlite_batch(statement)
                .await
                .expect("API key fixture should insert");
        }
        database
            .execute_sqlite_batch(
                "INSERT INTO credit_account (id, api_key_id, currency, status, revision, created_at, updated_at, closed_at) VALUES
                    (1201, 1101, 'CNY', 'OPEN', 0, 1, 1, NULL),
                    (1202, 1102, 'USD', 'OPEN', 0, 1, 1, NULL),
                    (1203, 1106, 'CNY', 'OPEN', 0, 1, 1, NULL);",
            )
            .await
            .expect("credit account fixture should insert");
    }

    #[tokio::test]
    async fn sqlite_snapshot_reads_full_graph_and_applies_selection_matrix() {
        let database =
            TestDatabase::new_sqlite_default("r94-r95-portable-config-snapshot.sqlite").await;
        seed_snapshot_fixture(&database).await;

        let snapshot = PortableConfigSnapshot::load(&database.runtime(), 100)
            .await
            .expect("snapshot should load");
        let counts = snapshot.counts();
        assert_eq!(counts.providers, 1);
        assert_eq!(counts.sources, 1);
        assert_eq!(counts.provider_credentials, 1);
        assert_eq!(counts.physical_models, 1);
        assert_eq!(counts.source_selections, 1);
        assert_eq!(counts.logical_models, 1);
        assert_eq!(counts.patch_variants, 1);
        assert_eq!(counts.patch_rules, 1);
        assert_eq!(counts.rate_cards, 1);
        assert_eq!(counts.rate_versions, 2);
        assert_eq!(counts.price_bands, 1);
        assert_eq!(counts.price_items, 1);
        assert_eq!(counts.time_windows, 1);
        assert_eq!(counts.model_bindings, 1);
        assert_eq!(counts.promotions, 2);
        assert_eq!(counts.api_keys, 2);
        assert!(!snapshot.providers[0].is_enabled);
        assert!(!snapshot.sources[0].is_enabled);
        assert_eq!(snapshot.physical_models[0].billing_mode, "METERED");
        assert_eq!(
            snapshot.physical_models[0].source_selection_mode,
            "EXPLICIT"
        );
        assert_eq!(snapshot.rate_versions[1].state, "PUBLISHED");
        assert_eq!(snapshot.rate_versions[1].effective_from, Some(123456));
        assert_eq!(snapshot.promotions[1].terminated_at, None);
        assert_eq!(snapshot.downstream_key_selection.total, 6);
        assert_eq!(snapshot.downstream_key_selection.included, 2);
        assert_eq!(snapshot.downstream_key_selection.skipped_deleted, 1);
        assert_eq!(snapshot.downstream_key_selection.skipped_disabled, 1);
        assert_eq!(snapshot.downstream_key_selection.skipped_expired, 1);
        assert_eq!(
            snapshot.downstream_key_selection.skipped_invalid_credential,
            1
        );
        assert_eq!(snapshot.downstream_api_keys[0].account_currency, "CNY");
        assert!(matches!(
            snapshot.downstream_api_keys[0].secret,
            StoredSecretEnvelopeState::Complete(_)
        ));
        assert!(matches!(
            snapshot.downstream_api_keys[1].secret,
            StoredSecretEnvelopeState::Absent
        ));
        let debug = format!("{snapshot:?}");
        assert!(!debug.contains(&"a".repeat(64)));
        assert!(!debug.contains("canary description"));
    }

    #[tokio::test]
    async fn sqlite_snapshot_excludes_descendants_of_soft_deleted_parents() {
        let database =
            TestDatabase::new_sqlite_default("r94-r95-portable-config-snapshot-orphan.sqlite")
                .await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode)
                 VALUES (1, 'deleted-provider', 'Deleted Provider', FALSE, 99, 1, 1, 'QUEUE');
                 INSERT INTO upstream_source (
                    id, provider_id, profile_type, reported_cost_profile, base_url,
                    use_proxy, chat_completions_enabled, embeddings_enabled,
                    rerank_enabled, is_enabled, is_default, deleted_at, created_at, updated_at
                 ) VALUES (101, 1, 'OPENAI_COMPATIBLE', 'NONE', 'https://orphan.invalid',
                    FALSE, TRUE, TRUE, TRUE, FALSE, FALSE, 99, 1, 99);
                 INSERT INTO model (
                    id, provider_id, model_name, model_kind, source_selection_mode,
                    billing_mode, is_enabled, is_direct_access_enabled, deleted_at,
                    created_at, updated_at
                 ) VALUES (201, 1, 'surviving-child', 'CHAT', 'EXPLICIT', 'FREE',
                    TRUE, TRUE, NULL, 1, 1);
                 INSERT INTO logical_model (
                    id, name, model_kind, target_model_id, is_enabled, revision,
                    deleted_at, created_at, updated_at
                 ) VALUES (301, 'excluded-logical', 'CHAT', 201, TRUE, 0, NULL, 1, 1);",
            )
        .await
        .expect("soft-deleted parent fixture should insert");

        let snapshot = PortableConfigSnapshot::load(&database.runtime(), 100)
            .await
            .expect("snapshot should remain closed over included parents");
        assert!(snapshot.providers.is_empty());
        assert!(snapshot.sources.is_empty());
        assert!(snapshot.physical_models.is_empty());
        assert!(snapshot.logical_models.is_empty());
    }

    #[tokio::test]
    async fn sqlite_snapshot_uniqueness_matches_enabled_row_indexes() {
        let database = TestDatabase::new_sqlite_default(
            "r94-r95-portable-config-snapshot-inactive-duplicates.sqlite",
        )
        .await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                 ) VALUES
                    (1, 'replacement-key', 'disabled one', FALSE, NULL, 1, 1, 'QUEUE'),
                    (2, 'replacement-key', 'disabled two', FALSE, NULL, 1, 1, 'QUEUE'),
                    (3, 'replacement-key', 'enabled replacement', TRUE, NULL, 1, 1, 'QUEUE');
                 INSERT INTO model (
                    id, provider_id, model_name, model_kind, source_selection_mode,
                    billing_mode, is_enabled, is_direct_access_enabled, deleted_at,
                    created_at, updated_at
                 ) VALUES
                    (11, 1, 'replacement-model', 'CHAT', 'INHERIT_ALL', 'FREE', FALSE, FALSE, NULL, 1, 1),
                    (12, 1, 'replacement-model', 'CHAT', 'INHERIT_ALL', 'FREE', FALSE, FALSE, NULL, 1, 1),
                    (13, 1, 'replacement-model', 'CHAT', 'INHERIT_ALL', 'FREE', TRUE, FALSE, NULL, 1, 1);",
            )
            .await
            .expect("inactive duplicate fixture should be legal");

        let snapshot = PortableConfigSnapshot::load(&database.runtime(), 100)
            .await
            .expect("legal inactive duplicates must not make Export fail");
        assert_eq!(snapshot.providers.len(), 3);
        assert_eq!(snapshot.physical_models.len(), 3);
    }

    #[tokio::test]
    async fn sqlite_snapshot_barrier_prevents_mixed_provider_version() {
        let database =
            TestDatabase::new_sqlite_default("r94-r95-portable-config-snapshot-barrier.sqlite")
                .await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode)
                 VALUES (1, 'barrier-provider', 'before', TRUE, NULL, 1, 1, 'QUEUE');",
            )
            .await
            .expect("barrier fixture should insert");
        let barrier = SnapshotTestBarrier::new();
        let writer_database = database.clone();
        let runtime = database.runtime();
        let snapshot_barrier = barrier.clone();
        let snapshot_task = tokio::spawn(async move {
            PortableConfigSnapshot::load_with_barrier(&runtime, 100, &snapshot_barrier).await
        });
        let writer = tokio::spawn(async move {
            writer_database
                .execute_sqlite_batch(
                    "UPDATE provider SET name = 'after', updated_at = 2 WHERE id = 1",
                )
                .await
        });
        barrier.wait_until_reached().await;
        barrier.release();
        let snapshot = snapshot_task
            .await
            .expect("snapshot task should join")
            .expect("barrier snapshot should load");
        writer
            .await
            .expect("snapshot writer task should join")
            .expect("snapshot writer should succeed");
        assert_eq!(snapshot.providers[0].name, "before");
        let after = database
            .execute_sqlite_batch("UPDATE provider SET name = name WHERE id = 1")
            .await;
        assert!(after.is_ok());
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
    async fn postgres17_snapshot_reads_through_the_same_adapter() {
        let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
            .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
        let database = TestDatabase::new_postgres(&database_url).await;
        let snapshot = PortableConfigSnapshot::load(&database.runtime(), 1_800_000_000_000)
            .await
            .expect("PostgreSQL snapshot should load");
        assert_eq!(
            snapshot.counts().api_keys,
            snapshot.downstream_api_keys.len() as u64
        );
    }
}
