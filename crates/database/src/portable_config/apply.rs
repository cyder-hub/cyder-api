//! Atomic target-side application of a Portable Config graph.
//!
//! The service layer owns planning, target identity allocation, and secret
//! transformation.  This module owns exactly one thing: committing that
//! already-validated graph, together with its final receipt, as one database
//! transaction.  It intentionally does not call CRUD repositories, publish
//! events, refresh runtime state, or perform network work.

use std::collections::BTreeSet;

use diesel::{
    QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Binary, Bool, Integer, Nullable, SmallInt, Text},
};
use diesel_async::SimpleAsyncConnection;
use thiserror::Error;

use cyder_domain::credit::AccountCurrency;
use cyder_domain::enums::{
    BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, RequestPatchOperation,
    RequestPatchPlacement, UpstreamProfileType,
};
use cyder_domain::portable_config::{SafeInsertSummary, SafeModuleSummary};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    schema::db_enum::{
        AccountCurrencyMapping, BillingModeMapping, DbAccountCurrency, DbBillingMode, DbModelKind,
        DbProviderApiKeyMode, DbReportedCostProfile, DbRequestPatchOperation,
        DbRequestPatchPlacement, DbUpstreamProfileType, ModelKindMapping,
        ProviderApiKeyModeMapping, ReportedCostProfileMapping, RequestPatchOperationMapping,
        RequestPatchPlacementMapping, UpstreamProfileTypeMapping,
    },
};

use super::{
    CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, ConfigurationTableCount,
    PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION, PORTABLE_CONFIG_RECEIPT_RESOURCE_SCHEMA_VERSION,
    PortableConfigApplyApiKey, PortableConfigApplyGraph, PortableConfigImportReceipt,
    PortableConfigReceiptLookup,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortableConfigApplyOutcome {
    Applied,
    AlreadyApplied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyResult {
    pub outcome: PortableConfigApplyOutcome,
    pub receipt: PortableConfigImportReceipt,
}

#[derive(Debug, Error)]
pub enum PortableConfigApplyError {
    #[error("portable config apply graph is invalid")]
    GraphInvalid,
    #[error("portable config manifest identity conflicts with an existing receipt")]
    ManifestConflict,
    #[error("portable config package digest conflicts with an existing receipt")]
    DigestConflict,
    #[error("portable config target changed since planning")]
    TargetChanged,
    #[error("portable config apply encountered a concurrent transaction conflict")]
    ConcurrentConflict,
    #[error("portable config apply stage failed: {0}")]
    InjectedFailure(String),
    #[error("portable config receipt serialization failed")]
    Serialization,
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

#[cfg(any(test, feature = "test-support"))]
mod failpoints {
    use std::sync::{Mutex, OnceLock};

    static ACTIVE: OnceLock<Mutex<Option<String>>> = OnceLock::new();

    fn active() -> &'static Mutex<Option<String>> {
        ACTIVE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn set(stage: &str) {
        *active().lock().expect("portable config failpoint mutex") = Some(stage.to_string());
    }

    pub(super) fn clear() {
        *active().lock().expect("portable config failpoint mutex") = None;
    }

    pub(super) fn hit(stage: &str) -> bool {
        active()
            .lock()
            .expect("portable config failpoint mutex")
            .as_deref()
            == Some(stage)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn set_apply_failpoint(stage: &str) {
    failpoints::set(stage);
}

#[cfg(any(test, feature = "test-support"))]
pub fn clear_apply_failpoint() {
    failpoints::clear();
}

fn check_failpoint(stage: &str) -> Result<(), PortableConfigApplyError> {
    #[cfg(any(test, feature = "test-support"))]
    if failpoints::hit(stage) {
        return Err(PortableConfigApplyError::InjectedFailure(stage.to_string()));
    }
    let _ = stage;
    Ok(())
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

impl PortableConfigApplyResult {
    pub fn is_new_commit(&self) -> bool {
        self.outcome == PortableConfigApplyOutcome::Applied
    }
}

macro_rules! apply_transaction {
    ($connection:expr, $graph:expr, $begin_sql:expr, $commit_hook:expr) => {{
        async move {
            let connection = $connection;
            let graph = &$graph;

            connection
                .batch_execute($begin_sql)
                .await
                .map_err(|error| map_database_error("begin", error))?;

            let result = async {
                let receipt_state = lookup_receipt!(
                    connection,
                    graph.manifest_id.as_str(),
                    graph.package_digest.as_str()
                )?;
                match receipt_state {
                    PortableConfigReceiptLookup::Exact(receipt) => {
                        return Ok(PortableConfigApplyResult {
                            outcome: PortableConfigApplyOutcome::AlreadyApplied,
                            receipt,
                        });
                    }
                    PortableConfigReceiptLookup::ManifestConflict => {
                        return Err(PortableConfigApplyError::ManifestConflict);
                    }
                    PortableConfigReceiptLookup::DigestConflict => {
                        return Err(PortableConfigApplyError::DigestConflict);
                    }
                    PortableConfigReceiptLookup::None => {}
                }

                let target = load_target_snapshot!(connection)?;
                if target.tables
                    != graph
                        .target_configuration_tables
                        .iter()
                        .map(|(table, count)| ConfigurationTableCount {
                            table: table.clone(),
                            count: *count,
                        })
                        .collect::<Vec<_>>()
                    || target.key_verifiers != graph.target_key_verifiers
                    || !target.is_clean()
                {
                    return Err(PortableConfigApplyError::TargetChanged);
                }

                insert_graph!(connection, graph);

                check_failpoint("receipt")?;
                let module_counts_json = serde_json::to_string(&graph.source_module_summary)
                    .map_err(|_| PortableConfigApplyError::Serialization)?;
                let apply_summary_json = serde_json::to_string(&graph.counts)
                    .map_err(|_| PortableConfigApplyError::Serialization)?;
                let inserted = diesel_async::RunQueryDsl::execute(
                    diesel::sql_query(
                        "INSERT INTO portable_config_import_receipt (
                            manifest_id, package_digest, container_version,
                            resource_schema_version, exported_at, applied_at,
                            module_counts_json, apply_summary_json
                        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    )
                    .bind::<Text, _>(&graph.manifest_id)
                    .bind::<Text, _>(&graph.package_digest)
                    .bind::<Integer, _>(PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION)
                    .bind::<Integer, _>(PORTABLE_CONFIG_RECEIPT_RESOURCE_SCHEMA_VERSION)
                    .bind::<BigInt, _>(graph.exported_at)
                    .bind::<BigInt, _>(graph.apply_now)
                    .bind::<Text, _>(&module_counts_json)
                    .bind::<Text, _>(&apply_summary_json),
                    &mut *connection,
                )
                .await
                .map_err(|error| map_database_error("receipt insert", error))?;
                if inserted != 1 {
                    return Err(PortableConfigApplyError::ConcurrentConflict);
                }

                Ok(PortableConfigApplyResult {
                    outcome: PortableConfigApplyOutcome::Applied,
                    receipt: PortableConfigImportReceipt {
                        manifest_id: graph.manifest_id.clone(),
                        package_digest: graph.package_digest.clone(),
                        container_version: PORTABLE_CONFIG_RECEIPT_CONTAINER_VERSION,
                        resource_schema_version: PORTABLE_CONFIG_RECEIPT_RESOURCE_SCHEMA_VERSION,
                        exported_at: graph.exported_at,
                        applied_at: graph.apply_now,
                        module_counts_json,
                        apply_summary_json,
                    },
                })
            }
            .await;

            match result {
                Ok(value) => {
                    let commit_result = if check_failpoint("commit").is_err() {
                        Err(PortableConfigApplyError::InjectedFailure(
                            "commit".to_string(),
                        ))
                    } else {
                        connection
                            .batch_execute("COMMIT")
                            .await
                            .map_err(|error| map_database_error("commit", error))
                    };
                    if let Err(error) = commit_result {
                        let _ = connection.batch_execute("ROLLBACK").await;
                        return Err(error);
                    }
                    if value.is_new_commit()
                        && let Some(commit_hook) = $commit_hook.take()
                    {
                        commit_hook();
                    }
                    Ok(value)
                }
                Err(error) => {
                    let _ = connection.batch_execute("ROLLBACK").await;
                    Err(error)
                }
            }
        }
        .await
    }};
}

macro_rules! insert_graph {
    ($connection:expr, $graph:expr) => {{
        let connection = &mut *$connection;

        check_failpoint("providers")?;
        for row in &$graph.providers {
            execute_insert!(
                connection,
                "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                ) VALUES ($1, $2, $3, $4, NULL, $5, $6, $7)",
                "provider insert",
                [BigInt, Text, Text, Bool, BigInt, BigInt, ProviderApiKeyModeMapping],
                row.id,
                row.provider_key.as_str(),
                row.name.as_str(),
                row.is_enabled,
                row.created_at,
                row.updated_at,
                db_provider_api_key_mode(&row.provider_api_key_mode)?
            );
        }

        check_failpoint("provider_credentials")?;
        for row in &$graph.provider_credentials {
            let secret = &row.encrypted_secret;
            execute_insert!(
                connection,
                "INSERT INTO provider_api_key (
                    id, provider_id, description, key_prefix, key_last4,
                    secret_ciphertext, secret_nonce, secret_format_version,
                    secret_key_fingerprint, secret_hmac, deleted_at,
                    is_enabled, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NULL, $11, $12, $13)",
                "provider credential insert",
                [
                    BigInt, BigInt, Nullable<Text>, Text, Text, Binary, Binary, Integer,
                    Text, Text, Bool, BigInt, BigInt
                ],
                row.id,
                row.provider_id,
                row.description.as_deref(),
                row.key_prefix.as_str(),
                row.key_last4.as_str(),
                secret.ciphertext(),
                secret.nonce(),
                secret.format_version(),
                secret.key_fingerprint(),
                row.secret_hmac.as_str(),
                row.is_enabled,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("sources")?;
        for row in &$graph.sources {
            // `credential_id` is intentionally absent from this insert: the
            // current runtime resolves credentials through the provider pool.
            execute_insert!(
                connection,
                "INSERT INTO upstream_source (
                    id, provider_id, profile_type, reported_cost_profile, base_url,
                    use_proxy, chat_completions_enabled, chat_completions_path_override,
                    embeddings_enabled, embeddings_path_override, rerank_enabled,
                    rerank_path_override, is_enabled, is_default, deleted_at,
                    created_at, updated_at
                ) VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12,
                    $13, $14, NULL, $15, $16
                )",
                "source insert",
                [
                    BigInt, BigInt, UpstreamProfileTypeMapping, ReportedCostProfileMapping, Text, Bool,
                    Nullable<Bool>, Nullable<Text>,
                    Nullable<Bool>, Nullable<Text>, Nullable<Bool>, Nullable<Text>, Bool,
                    Bool, BigInt, BigInt
                ],
                row.id,
                row.provider_id,
                db_upstream_profile_type(&row.profile_type)?,
                db_reported_cost_profile(&row.reported_cost_profile)?,
                row.base_url.as_str(),
                row.use_proxy,
                row.chat_completions_enabled,
                row.chat_completions_path_override.as_deref(),
                row.embeddings_enabled,
                row.embeddings_path_override.as_deref(),
                row.rerank_enabled,
                row.rerank_path_override.as_deref(),
                row.is_enabled,
                row.is_default,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("physical_models")?;
        for row in &$graph.physical_models {
            execute_insert!(
                connection,
                "INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, billing_mode, is_enabled,
                    is_direct_access_enabled, deleted_at, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL, $10, $11)",
                "physical model insert",
                [
                    BigInt, BigInt, Text, Nullable<Text>, ModelKindMapping, Text, BillingModeMapping, Bool,
                    Bool, BigInt, BigInt
                ],
                row.id,
                row.provider_id,
                row.model_name.as_str(),
                row.real_model_name.as_deref(),
                db_model_kind(&row.model_kind)?,
                row.source_selection_mode.as_str(),
                db_billing_mode(&row.billing_mode)?,
                row.is_enabled,
                row.is_direct_access_enabled,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("source_selections")?;
        for row in &$graph.source_selections {
            execute_insert!(
                connection,
                "INSERT INTO model_source_binding (
                    model_id, source_id, is_default, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5)",
                "source selection insert",
                [BigInt, BigInt, Bool, BigInt, BigInt],
                row.model_id,
                row.source_id,
                row.is_default,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("logical_models")?;
        for row in &$graph.logical_models {
            execute_insert!(
                connection,
                "INSERT INTO logical_model (
                    id, name, description, model_kind, target_model_id,
                    is_enabled, revision, deleted_at, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, $8, $9)",
                "logical model insert",
                [
                    BigInt, Text, Nullable<Text>, ModelKindMapping, BigInt, Bool, BigInt, BigInt,
                    BigInt
                ],
                row.id,
                row.name.as_str(),
                row.description.as_deref(),
                db_model_kind(&row.model_kind)?,
                row.target_model_id,
                row.is_enabled,
                row.revision,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("patch_variants")?;
        for row in &$graph.patch_variants {
            execute_insert!(
                connection,
                "INSERT INTO request_patch_variant (
                    id, source_id, model_id, suffix, enabled, expose_in_models,
                    deleted_at, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, NULL, $7, $8)",
                "patch variant insert",
                [
                    BigInt, BigInt, Nullable<BigInt>, Nullable<Text>, Bool, Bool, BigInt, BigInt
                ],
                row.id,
                row.source_id,
                row.model_id,
                row.suffix.as_deref(),
                row.is_enabled,
                row.expose_in_models,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("patch_rules")?;
        for row in &$graph.patch_rules {
            execute_insert!(
                connection,
                "INSERT INTO request_patch_rule (
                    id, variant_id, placement, target, operation, value_json,
                    description, deleted_at, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, $8, $9)",
                "patch rule insert",
                [
                    BigInt, BigInt, RequestPatchPlacementMapping, Text, RequestPatchOperationMapping,
                    Nullable<Text>, Nullable<Text>, BigInt, BigInt
                ],
                row.id,
                row.variant_id,
                db_request_patch_placement(&row.placement)?,
                row.target.as_str(),
                db_request_patch_operation(&row.operation)?,
                row.value_json.as_deref(),
                row.description.as_deref(),
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("rate_cards")?;
        for row in &$graph.rate_cards {
            execute_insert!(
                connection,
                "INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                "rate card insert",
                [
                    BigInt, Text, Text, Nullable<Text>, ModelKindMapping, Text, Text, BigInt, BigInt,
                    BigInt
                ],
                row.id,
                row.name.as_str(),
                row.name_key.as_str(),
                row.description.as_deref(),
                db_model_kind(&row.model_kind)?,
                row.currency_code.as_str(),
                row.state.as_str(),
                row.revision,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("rate_versions")?;
        for row in &$graph.rate_versions {
            execute_insert!(
                connection,
                "INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision,
                    effective_from, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                "rate version insert",
                [BigInt, BigInt, BigInt, Text, BigInt, Nullable<BigInt>, BigInt, BigInt],
                row.id,
                row.rate_card_id,
                row.version_number,
                row.state.as_str(),
                row.revision,
                row.effective_from,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("price_bands")?;
        for row in &$graph.price_bands {
            execute_insert!(
                connection,
                "INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5)",
                "price band insert",
                [BigInt, BigInt, BigInt, BigInt, BigInt],
                row.id,
                row.version_id,
                row.min_total_input_tokens,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("price_items")?;
        for row in &$graph.price_items {
            execute_insert!(
                connection,
                "INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                "price item insert",
                [
                    BigInt, BigInt, Text, BigInt, BigInt, Nullable<Text>, BigInt, BigInt
                ],
                row.id,
                row.price_band_id,
                row.meter.as_str(),
                row.amount_picos,
                row.pricing_quantity,
                row.charge_trigger.as_deref(),
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("time_windows")?;
        for row in &$graph.time_windows {
            execute_insert!(
                connection,
                "INSERT INTO rate_card_tou_window (
                    id, version_id, weekday, start_minute, end_minute,
                    multiplier_ppm, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                "time window insert",
                [BigInt, BigInt, SmallInt, SmallInt, SmallInt, BigInt, BigInt, BigInt],
                row.id,
                row.version_id,
                row.weekday,
                row.start_minute,
                row.end_minute,
                row.multiplier_ppm,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("model_bindings")?;
        for row in &$graph.model_bindings {
            execute_insert!(
                connection,
                "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                ) VALUES ($1, $2, $3, $4, $5)",
                "model binding insert",
                [BigInt, BigInt, BigInt, BigInt, BigInt],
                row.model_id,
                row.rate_card_id,
                row.revision,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("promotions")?;
        for row in &$graph.promotions {
            execute_insert!(
                connection,
                "INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision, cancelled_at,
                    terminated_at, created_at, updated_at
                ) VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14
                )",
                "promotion insert",
                [
                    BigInt, Text, Nullable<Text>, Text, Nullable<BigInt>, Nullable<BigInt>, BigInt,
                    BigInt, Nullable<BigInt>, BigInt, Nullable<BigInt>, Nullable<BigInt>, BigInt,
                    BigInt
                ],
                row.id,
                row.name.as_str(),
                row.description.as_deref(),
                row.scope.as_str(),
                row.provider_id,
                row.model_id,
                row.multiplier_ppm,
                row.starts_at,
                row.ends_at,
                row.revision,
                row.cancelled_at,
                row.terminated_at,
                row.created_at,
                row.updated_at
            );
        }

        check_failpoint("api_keys")?;
        for row in &$graph.api_keys {
            insert_api_key!(connection, row);
        }

        check_failpoint("credit_accounts")?;
        for row in &$graph.api_keys {
            let account = &row.credit_account;
            execute_insert!(
                connection,
                "INSERT INTO credit_account (
                    id, api_key_id, currency, status, revision,
                    created_at, updated_at, closed_at
                ) VALUES ($1, $2, $3, 'OPEN', $4, $5, $6, NULL)",
                "credit account insert",
                [BigInt, BigInt, AccountCurrencyMapping, BigInt, BigInt, BigInt],
                account.id,
                account.api_key_id,
                db_account_currency(account.currency),
                account.revision,
                account.created_at,
                account.updated_at
            );
        }

        check_failpoint("credit_projections")?;
        for row in &$graph.api_keys {
            let account = &row.credit_account;
            execute_insert!(
                connection,
                "INSERT INTO credit_balance_projection (
                    credit_account_id, revision, available_amount_picos,
                    consumed_amount_picos, unknown_exposure_count,
                    last_transaction_id, updated_at
                ) VALUES ($1, $2, 0, 0, 0, NULL, $3)",
                "credit projection insert",
                [BigInt, BigInt, BigInt],
                account.id,
                account.revision,
                account.updated_at
            );
        }
    }};
}

macro_rules! execute_insert {
    ($connection:expr, $sql:expr, $operation:expr, [$($type:ty),*], $($value:expr),* $(,)?) => {{
        let changed = diesel_async::RunQueryDsl::execute(
            bind_values!(diesel::sql_query($sql); [$($type),*]; [$($value),*]),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error($operation, error))?;
        if changed != 1 {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }};
}

macro_rules! bind_values {
    ($query:expr; []; []) => { $query };
    ($query:expr; [$type:ty $(, $types:ty)*]; [$value:expr $(, $values:expr)*]) => {
        bind_values!(
            $query.bind::<$type, _>($value);
            [$($types),*];
            [$($values),*]
        )
    };
}

// PostgreSQL stores these values as native enum columns while SQLite stores
// the same contract as TEXT.  Binding the Diesel enum mapping keeps one
// insert path valid for both backends and prevents PostgreSQL from treating a
// bound TEXT parameter as an implicit enum cast.
fn db_provider_api_key_mode(value: &str) -> Result<DbProviderApiKeyMode, PortableConfigApplyError> {
    let value = match value {
        "QUEUE" => ProviderApiKeyMode::Queue,
        "RANDOM" => ProviderApiKeyMode::Random,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbProviderApiKeyMode::from(value))
}

fn db_upstream_profile_type(
    value: &str,
) -> Result<DbUpstreamProfileType, PortableConfigApplyError> {
    let value = match value {
        "OPENAI" => UpstreamProfileType::Openai,
        "OPENAI_COMPATIBLE" => UpstreamProfileType::OpenaiCompatible,
        "GEMINI" => UpstreamProfileType::Gemini,
        "VERTEX" => UpstreamProfileType::Vertex,
        "ANTHROPIC" => UpstreamProfileType::Anthropic,
        "RESPONSES" => UpstreamProfileType::Responses,
        "GEMINI_OPENAI" => UpstreamProfileType::GeminiOpenai,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbUpstreamProfileType::from(value))
}

fn db_reported_cost_profile(
    value: &str,
) -> Result<DbReportedCostProfile, PortableConfigApplyError> {
    let value = match value {
        "NONE" => ReportedCostProfile::None,
        "OPENROUTER_USAGE_COST_USD" => ReportedCostProfile::OpenrouterUsageCostUsd,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbReportedCostProfile::from(value))
}

fn db_model_kind(value: &str) -> Result<DbModelKind, PortableConfigApplyError> {
    let value = match value {
        "CHAT" => ModelKind::Chat,
        "EMBEDDING" => ModelKind::Embedding,
        "RERANK" => ModelKind::Rerank,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbModelKind::from(value))
}

fn db_billing_mode(value: &str) -> Result<DbBillingMode, PortableConfigApplyError> {
    let value = match value {
        "FREE" => BillingMode::Free,
        "METERED" => BillingMode::Metered,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbBillingMode::from(value))
}

fn db_request_patch_placement(
    value: &str,
) -> Result<DbRequestPatchPlacement, PortableConfigApplyError> {
    let value = match value {
        "HEADER" => RequestPatchPlacement::Header,
        "QUERY" => RequestPatchPlacement::Query,
        "BODY" => RequestPatchPlacement::Body,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbRequestPatchPlacement::from(value))
}

fn db_request_patch_operation(
    value: &str,
) -> Result<DbRequestPatchOperation, PortableConfigApplyError> {
    let value = match value {
        "SET" => RequestPatchOperation::Set,
        "REMOVE" => RequestPatchOperation::Remove,
        _ => return Err(PortableConfigApplyError::GraphInvalid),
    };
    Ok(DbRequestPatchOperation::from(value))
}

fn db_account_currency(value: AccountCurrency) -> DbAccountCurrency {
    DbAccountCurrency::from(value)
}

macro_rules! insert_api_key {
    ($connection:expr, $row:expr) => {{
        let row: &PortableConfigApplyApiKey = $row;
        let changed = if let Some(secret) = &row.secret {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(
                    "INSERT INTO api_key (
                        id, api_key_hash, key_prefix, key_last4, name, description,
                        default_action, is_enabled, expires_at, rate_limit_rpm,
                        max_concurrent_requests, quota_daily_requests, quota_daily_tokens,
                        quota_monthly_tokens, secret_ciphertext, secret_nonce,
                        secret_format_version, secret_key_fingerprint, deleted_at,
                        created_at, updated_at
                    ) VALUES (
                        $1, $2, $3, $4, $5, $6, 'ALLOW', TRUE, $7, NULL, NULL,
                        NULL, NULL, NULL, $8, $9, $10, $11, NULL, $12, $13
                    )",
                )
                .bind::<BigInt, _>(row.id)
                .bind::<Text, _>(&row.api_key_hash)
                .bind::<Text, _>(&row.key_prefix)
                .bind::<Text, _>(&row.key_last4)
                .bind::<Text, _>(&row.name)
                .bind::<Nullable<Text>, _>(row.description.as_deref())
                .bind::<Nullable<BigInt>, _>(row.expires_at)
                .bind::<Binary, _>(secret.ciphertext())
                .bind::<Binary, _>(secret.nonce())
                .bind::<Integer, _>(secret.format_version())
                .bind::<Text, _>(secret.key_fingerprint())
                .bind::<BigInt, _>(row.created_at)
                .bind::<BigInt, _>(row.updated_at),
                &mut *$connection,
            )
            .await
        } else {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(
                    "INSERT INTO api_key (
                        id, api_key_hash, key_prefix, key_last4, name, description,
                        default_action, is_enabled, expires_at, rate_limit_rpm,
                        max_concurrent_requests, quota_daily_requests, quota_daily_tokens,
                        quota_monthly_tokens, secret_ciphertext, secret_nonce,
                        secret_format_version, secret_key_fingerprint, deleted_at,
                        created_at, updated_at
                    ) VALUES (
                        $1, $2, $3, $4, $5, $6, 'ALLOW', TRUE, $7, NULL, NULL,
                        NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, $8, $9
                    )",
                )
                .bind::<BigInt, _>(row.id)
                .bind::<Text, _>(&row.api_key_hash)
                .bind::<Text, _>(&row.key_prefix)
                .bind::<Text, _>(&row.key_last4)
                .bind::<Text, _>(&row.name)
                .bind::<Nullable<Text>, _>(row.description.as_deref())
                .bind::<Nullable<BigInt>, _>(row.expires_at)
                .bind::<BigInt, _>(row.created_at)
                .bind::<BigInt, _>(row.updated_at),
                &mut *$connection,
            )
            .await
        }
        .map_err(|error| map_database_error("api key insert", error))?;
        if changed != 1 {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }};
}

macro_rules! lookup_receipt {
    ($connection:expr, $manifest_id:expr, $package_digest:expr) => {{
        let by_manifest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
            diesel::sql_query(
                "SELECT manifest_id, package_digest, container_version,
                 resource_schema_version, exported_at, applied_at,
                 module_counts_json, apply_summary_json
                 FROM portable_config_import_receipt WHERE manifest_id = $1",
            )
            .bind::<Text, _>($manifest_id),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("manifest receipt lookup", error))?;
        let by_digest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
            diesel::sql_query(
                "SELECT manifest_id, package_digest, container_version,
                 resource_schema_version, exported_at, applied_at,
                 module_counts_json, apply_summary_json
                 FROM portable_config_import_receipt WHERE package_digest = $1",
            )
            .bind::<Text, _>($package_digest),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("digest receipt lookup", error))?;

        let manifest_receipt = by_manifest
            .into_iter()
            .next()
            .map(PortableConfigImportReceipt::from);
        let digest_receipt = by_digest
            .into_iter()
            .next()
            .map(PortableConfigImportReceipt::from);
        Ok::<PortableConfigReceiptLookup, PortableConfigApplyError>(
            match (manifest_receipt, digest_receipt) {
                (None, None) => PortableConfigReceiptLookup::None,
                (Some(receipt), None) if receipt.package_digest == $package_digest => {
                    PortableConfigReceiptLookup::Exact(receipt)
                }
                (None, Some(receipt)) if receipt.manifest_id == $manifest_id => {
                    PortableConfigReceiptLookup::Exact(receipt)
                }
                (Some(left), Some(right))
                    if left.manifest_id == right.manifest_id
                        && left.package_digest == right.package_digest
                        && left.manifest_id == $manifest_id
                        && left.package_digest == $package_digest =>
                {
                    PortableConfigReceiptLookup::Exact(left)
                }
                (Some(_), _) => PortableConfigReceiptLookup::ManifestConflict,
                (_, Some(_)) => PortableConfigReceiptLookup::DigestConflict,
            },
        )
    }};
}

macro_rules! load_target_snapshot {
    ($connection:expr) => {{
        let mut tables = Vec::with_capacity(CONFIGURATION_REGISTRY_TABLES.len());
        for table in CONFIGURATION_REGISTRY_TABLES {
            let row = diesel_async::RunQueryDsl::get_result::<CountRow>(
                diesel::sql_query(format!("SELECT COUNT(*) AS count FROM {table}")),
                &mut *$connection,
            )
            .await
            .map_err(|error| map_database_error("target eligibility lookup", error))?;
            let count =
                u64::try_from(row.count).map_err(|_| PortableConfigApplyError::GraphInvalid)?;
            if count > cyder_domain::portable_config::MAX_MANIFEST_COUNT as u64 {
                return Err(PortableConfigApplyError::GraphInvalid);
            }
            tables.push(ConfigurationTableCount {
                table: table.to_string(),
                count,
            });
        }
        let rows = diesel_async::RunQueryDsl::load::<VerifierRow>(
            diesel::sql_query(
                "SELECT api_key_hash FROM api_key
                 WHERE deleted_at IS NULL ORDER BY api_key_hash",
            ),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("target key inventory lookup", error))?;
        Ok::<ConfigurationEligibilitySnapshot, PortableConfigApplyError>(
            ConfigurationEligibilitySnapshot {
                tables,
                key_verifiers: rows
                    .into_iter()
                    .map(|row| row.api_key_hash)
                    .collect::<BTreeSet<_>>(),
            },
        )
    }};
}

fn validate_graph(graph: &PortableConfigApplyGraph) -> Result<(), PortableConfigApplyError> {
    if graph.manifest_id.len() != 36
        || uuid::Uuid::parse_str(&graph.manifest_id).is_err()
        || graph.package_digest.len() != 64
        || graph.package_digest != graph.package_digest.to_ascii_lowercase()
        || !graph
            .package_digest
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || !valid_timestamp(graph.exported_at)
        || !valid_timestamp(graph.apply_now)
        || graph.target_configuration_tables.len() != CONFIGURATION_REGISTRY_TABLES.len()
        || graph
            .target_configuration_tables
            .iter()
            .zip(CONFIGURATION_REGISTRY_TABLES)
            .any(|((table, count), expected)| table != expected || *count != 0)
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }

    let counts = &graph.counts;
    let expected = SafeInsertSummary {
        providers: graph.providers.len() as u64,
        sources: graph.sources.len() as u64,
        provider_credentials: graph.provider_credentials.len() as u64,
        physical_models: graph.physical_models.len() as u64,
        source_selections: graph.source_selections.len() as u64,
        logical_models: graph.logical_models.len() as u64,
        patch_variants: graph.patch_variants.len() as u64,
        patch_rules: graph.patch_rules.len() as u64,
        rate_cards: graph.rate_cards.len() as u64,
        rate_versions: graph.rate_versions.len() as u64,
        price_bands: graph.price_bands.len() as u64,
        price_items: graph.price_items.len() as u64,
        time_windows: graph.time_windows.len() as u64,
        model_bindings: graph.model_bindings.len() as u64,
        promotions: graph.promotions.len() as u64,
        api_keys: graph.api_keys.len() as u64,
        skipped_existing: counts.skipped_existing,
        skipped_expired: counts.skipped_expired,
    };
    if counts != &expected
        || graph.source_module_summary != expected_modules(graph)
        || graph.source_module_summary.api_keys
            != counts
                .api_keys
                .checked_add(counts.skipped_existing)
                .and_then(|value| value.checked_add(counts.skipped_expired))
                .ok_or(PortableConfigApplyError::GraphInvalid)?
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }

    let mut ids = BTreeSet::new();
    for id in all_ids(graph) {
        if id <= 0 || !ids.insert(id) {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }
    for key in &graph.api_keys {
        if key.created_at != graph.apply_now
            || key.updated_at != graph.apply_now
            || !valid_timestamp(key.created_at)
            || key
                .expires_at
                .is_some_and(|expires_at| expires_at <= graph.apply_now)
            || key
                .expires_at
                .is_some_and(|expires_at| !valid_timestamp(expires_at))
            || key.can_reveal != key.secret.is_some()
            || !is_lower_hex_64(&key.api_key_hash)
            || key.credit_account.api_key_id != key.id
            || key.credit_account.created_at != graph.apply_now
            || key.credit_account.updated_at != graph.apply_now
            || key.credit_account.revision != 0
            || !valid_timestamp(key.credit_account.created_at)
            || key
                .secret
                .as_ref()
                .is_some_and(|secret| !valid_encrypted_secret(secret))
        {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }
    if graph
        .providers
        .iter()
        .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph.provider_credentials.iter().any(|row| {
            row.encrypted_secret.ciphertext().is_empty()
                || row.encrypted_secret.nonce().is_empty()
                || row.encrypted_secret.format_version() != 1
                || !is_lower_hex_64(row.encrypted_secret.key_fingerprint())
                || !is_lower_hex_64(&row.secret_hmac)
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph
            .sources
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph
            .physical_models
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph
            .source_selections
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph.logical_models.iter().any(|row| {
            row.revision != 0 || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph
            .patch_variants
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph
            .patch_rules
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph.rate_cards.iter().any(|row| {
            row.revision != 0 || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph.rate_versions.iter().any(|row| {
            row.revision != 0 || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph
            .price_bands
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph
            .price_items
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph
            .time_windows
            .iter()
            .any(|row| !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now))
        || graph.model_bindings.iter().any(|row| {
            row.revision != 0 || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
        })
        || graph.promotions.iter().any(|row| {
            row.revision != 0
                || !fresh_timestamps(row.created_at, row.updated_at, graph.apply_now)
                || !valid_timestamp(row.starts_at)
                || row.ends_at.is_some_and(|value| !valid_timestamp(value))
                || row
                    .cancelled_at
                    .is_some_and(|value| !valid_timestamp(value))
                || row
                    .terminated_at
                    .is_some_and(|value| !valid_timestamp(value))
        })
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }
    for key in &graph.target_key_verifiers {
        if !is_lower_hex_64(key) {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }
    Ok(())
}

fn valid_timestamp(value: i64) -> bool {
    value >= 0 && chrono::DateTime::<chrono::Utc>::from_timestamp_millis(value).is_some()
}

fn fresh_timestamps(created_at: i64, updated_at: i64, apply_now: i64) -> bool {
    created_at == apply_now && updated_at == apply_now
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn valid_encrypted_secret(secret: &crate::StoredSecretEnvelope) -> bool {
    !secret.ciphertext().is_empty()
        && !secret.nonce().is_empty()
        && secret.format_version() == 1
        && is_lower_hex_64(secret.key_fingerprint())
}

fn expected_modules(graph: &PortableConfigApplyGraph) -> SafeModuleSummary {
    SafeModuleSummary {
        providers: graph.providers.len() as u64,
        sources: graph.sources.len() as u64,
        provider_credentials: graph.provider_credentials.len() as u64,
        physical_models: graph.physical_models.len() as u64,
        source_selections: graph.source_selections.len() as u64,
        logical_models: graph.logical_models.len() as u64,
        patch_variants: graph.patch_variants.len() as u64,
        patch_rules: graph.patch_rules.len() as u64,
        rate_cards: graph.rate_cards.len() as u64,
        rate_versions: graph.rate_versions.len() as u64,
        price_bands: graph.price_bands.len() as u64,
        price_items: graph.price_items.len() as u64,
        time_windows: graph.time_windows.len() as u64,
        model_bindings: graph.model_bindings.len() as u64,
        promotions: graph.promotions.len() as u64,
        api_keys: graph.source_module_summary.api_keys,
    }
}

fn all_ids(graph: &PortableConfigApplyGraph) -> Vec<i64> {
    let mut ids = Vec::new();
    ids.extend(graph.providers.iter().map(|row| row.id));
    ids.extend(graph.provider_credentials.iter().map(|row| row.id));
    ids.extend(graph.sources.iter().map(|row| row.id));
    ids.extend(graph.physical_models.iter().map(|row| row.id));
    ids.extend(graph.logical_models.iter().map(|row| row.id));
    ids.extend(graph.patch_variants.iter().map(|row| row.id));
    ids.extend(graph.patch_rules.iter().map(|row| row.id));
    ids.extend(graph.rate_cards.iter().map(|row| row.id));
    ids.extend(graph.rate_versions.iter().map(|row| row.id));
    ids.extend(graph.price_bands.iter().map(|row| row.id));
    ids.extend(graph.price_items.iter().map(|row| row.id));
    ids.extend(graph.time_windows.iter().map(|row| row.id));
    ids.extend(graph.promotions.iter().map(|row| row.id));
    ids.extend(graph.api_keys.iter().map(|row| row.id));
    ids.extend(graph.api_keys.iter().map(|row| row.credit_account.id));
    ids
}

fn map_database_error(operation: &str, error: DieselError) -> PortableConfigApplyError {
    match &error {
        DieselError::DatabaseError(
            DatabaseErrorKind::UniqueViolation | DatabaseErrorKind::SerializationFailure,
            _,
        ) => PortableConfigApplyError::ConcurrentConflict,
        _ if error
            .to_string()
            .to_ascii_lowercase()
            .contains("database is locked")
            || error.to_string().to_ascii_lowercase().contains("busy") =>
        {
            PortableConfigApplyError::ConcurrentConflict
        }
        _ => PortableConfigApplyError::Persistence(PersistenceError::DatabaseFatal(Some(format!(
            "portable config {operation} failed: {error}"
        )))),
    }
}

/// Apply a target graph atomically and return the receipt that represents the
/// committed result.  An exact receipt is returned as `AlreadyApplied` before
/// the clean-target predicate is evaluated, which makes response-loss retry
/// safe even after the process has set its restart-required latch.
pub async fn apply(
    database: &DatabaseRuntime,
    graph: PortableConfigApplyGraph,
) -> Result<PortableConfigApplyResult, PortableConfigApplyError> {
    apply_with_commit_hook(database, graph, || {}).await
}

/// Apply a target graph and invoke `commit_hook` from the database operation
/// owner immediately after a new commit succeeds. The hook runs even when the
/// caller has dropped its result future or the runtime replaces that result
/// with an operation-deadline error.
pub async fn apply_with_commit_hook<F>(
    database: &DatabaseRuntime,
    graph: PortableConfigApplyGraph,
    commit_hook: F,
) -> Result<PortableConfigApplyResult, PortableConfigApplyError>
where
    F: FnOnce() + Send + 'static,
{
    validate_graph(&graph)?;
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let mut commit_hook = Some(commit_hook);
                match connection {
                    RuntimeConnection::Postgres(conn) => {
                        apply_transaction!(
                            &mut **conn,
                            graph,
                            "BEGIN ISOLATION LEVEL SERIALIZABLE",
                            commit_hook
                        )
                    }
                    RuntimeConnection::Sqlite(conn) => {
                        apply_transaction!(&mut **conn, graph, "BEGIN IMMEDIATE", commit_hook)
                    }
                }
            })
        })
        .await
}
