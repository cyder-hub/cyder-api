//! Atomic target-side application of a terminal Portable Config graph.

use std::collections::BTreeSet;

use diesel::{
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Binary, Bool, Integer, Nullable, SmallInt, Text},
};
use diesel_async::SimpleAsyncConnection;
use thiserror::Error;

use cyder_domain::{
    portable_config::{SafeInsertSummary, SafeModuleSummary},
    provider::balance::ProviderBalanceQueryConfig,
};

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
};

use super::{
    CONFIGURATION_REGISTRY_TABLES, ConfigurationEligibilitySnapshot, ConfigurationTableCount,
    PortableConfigApplyGraph, PortableConfigImportReceipt, PortableConfigReceiptLookup,
    PortableConfigReceiptSummaryV1, ReceiptRow, classify_receipts, parse_digest,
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

impl PortableConfigApplyResult {
    pub fn is_new_commit(&self) -> bool {
        self.outcome == PortableConfigApplyOutcome::Applied
    }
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
    #[allow(dead_code)]
    pub(super) fn set(stage: &str) {
        *active().lock().expect("portable failpoint mutex") = Some(stage.to_string());
    }
    #[allow(dead_code)]
    pub(super) fn clear() {
        *active().lock().expect("portable failpoint mutex") = None;
    }
    pub(super) fn hit(stage: &str) -> bool {
        active()
            .lock()
            .expect("portable failpoint mutex")
            .as_deref()
            == Some(stage)
    }
}

#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
pub fn set_apply_failpoint(stage: &str) {
    failpoints::set(stage);
}

#[cfg(any(test, feature = "test-support"))]
#[allow(dead_code)]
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

macro_rules! bind_values {
    ($query:expr; []; []) => { $query };
    ($query:expr; [$kind:ty $(, $kinds:ty)*]; [$value:expr $(, $values:expr)*]) => {
        bind_values!($query.bind::<$kind, _>($value); [$($kinds),*]; [$($values),*])
    };
}

macro_rules! insert {
    ($connection:expr, $operation:literal, $sql:literal, [$($kind:ty),*], [$($value:expr),*]) => {{
        let query = bind_values!(diesel::sql_query($sql); [$($kind),*]; [$($value),*]);
        let changed = diesel_async::RunQueryDsl::execute(query, &mut *$connection)
            .await
            .map_err(|error| map_database_error($operation, error))?;
        if changed != 1 {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }};
}

macro_rules! apply_transaction {
    ($connection:expr, $graph:expr, $begin:expr, $hook:expr) => {{
        async move {
            let connection = $connection;
            let graph = &$graph;
            connection.batch_execute($begin).await.map_err(|error| map_database_error("begin", error))?;
            let result = async {
                match lookup_receipt!(connection, graph)? {
                    PortableConfigReceiptLookup::Exact(receipt) => return Ok(PortableConfigApplyResult { outcome: PortableConfigApplyOutcome::AlreadyApplied, receipt }),
                    PortableConfigReceiptLookup::ManifestConflict => return Err(PortableConfigApplyError::ManifestConflict),
                    PortableConfigReceiptLookup::DigestConflict => return Err(PortableConfigApplyError::DigestConflict),
                    PortableConfigReceiptLookup::None => {}
                }
                let target = load_target_snapshot!(connection)?;
                if target.tables != graph.target_configuration_tables.iter().map(|(table, count)| ConfigurationTableCount { table: table.clone(), count: *count }).collect::<Vec<_>>()
                    || target.key_verifiers != graph.target_key_verifiers || !target.is_clean()
                {
                    return Err(PortableConfigApplyError::TargetChanged);
                }
                insert_graph!(connection, graph)?;
                check_failpoint("receipt")?;
                let receipt = PortableConfigImportReceipt::try_new(
                    graph.manifest_id.clone(), parse_digest(&graph.package_digest).map_err(|_| PortableConfigApplyError::GraphInvalid)?,
                    graph.source_resource_schema_version, graph.exported_at, graph.apply_now,
                    PortableConfigReceiptSummaryV1 { modules: graph.source_module_summary.clone(), inserted: graph.counts.clone() },
                ).map_err(|_| PortableConfigApplyError::Serialization)?;
                insert!(connection, "receipt insert", "INSERT INTO portable_config_import_receipt (manifest_id, package_digest, container_version, resource_schema_version, exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
                    [Text, Binary, SmallInt, SmallInt, BigInt, BigInt, SmallInt, Text, Binary],
                    [&receipt.manifest_id, receipt.package_digest.as_slice(), receipt.container_version, receipt.resource_schema_version, receipt.exported_at, receipt.applied_at, receipt.payload_schema_version, &receipt.summary_payload, receipt.summary_sha256.as_slice()]);
                Ok(PortableConfigApplyResult { outcome: PortableConfigApplyOutcome::Applied, receipt })
            }.await;
            match result {
                Ok(value) => {
                    if let Err(error) = check_failpoint("commit") {
                        let _ = connection.batch_execute("ROLLBACK").await;
                        return Err(error);
                    }
                    if let Err(error) = connection.batch_execute("COMMIT").await.map_err(|error| map_database_error("commit", error)) {
                        let _ = connection.batch_execute("ROLLBACK").await;
                        return Err(error);
                    }
                    if value.is_new_commit() && let Some(hook) = $hook.take() { hook(); }
                    Ok(value)
                }
                Err(error) => { let _ = connection.batch_execute("ROLLBACK").await; Err(error) }
            }
        }.await
    }};
}

macro_rules! lookup_receipt {
    ($connection:expr, $graph:expr) => {{
        let digest = parse_digest(&$graph.package_digest)
            .map_err(|_| PortableConfigApplyError::GraphInvalid)?;
        let columns = "manifest_id, package_digest, container_version, resource_schema_version, exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256";
        let by_manifest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
            diesel::sql_query(format!("SELECT {columns} FROM portable_config_import_receipt WHERE manifest_id = $1"))
                .bind::<Text, _>(&$graph.manifest_id),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("manifest receipt lookup", error))?;
        let by_digest = diesel_async::RunQueryDsl::load::<ReceiptRow>(
            diesel::sql_query(format!("SELECT {columns} FROM portable_config_import_receipt WHERE package_digest = $1"))
                .bind::<Binary, _>(digest.to_vec()),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("digest receipt lookup", error))?;
        classify_receipts(by_manifest, by_digest, &$graph.manifest_id, digest)
            .map_err(|_| PortableConfigApplyError::GraphInvalid)
    }};
}

macro_rules! load_target_snapshot {
    ($connection:expr) => {{
        use super::{CountRow, VerifierRow};
        let mut tables = Vec::with_capacity(CONFIGURATION_REGISTRY_TABLES.len());
        for table in CONFIGURATION_REGISTRY_TABLES {
            let row = diesel_async::RunQueryDsl::get_result::<CountRow>(
                diesel::sql_query(format!("SELECT COUNT(*) AS count FROM {table}")),
                &mut *$connection,
            )
            .await
            .map_err(|error| map_database_error("target eligibility lookup", error))?;
            tables.push(ConfigurationTableCount {
                table: table.to_string(),
                count: u64::try_from(row.count)
                    .map_err(|_| PortableConfigApplyError::GraphInvalid)?,
            });
        }
        let rows = diesel_async::RunQueryDsl::load::<VerifierRow>(
            diesel::sql_query("SELECT api_key_hash FROM api_key_credential WHERE revoked_at IS NULL AND api_key_hash IS NOT NULL ORDER BY api_key_hash"),
            &mut *$connection,
        )
        .await
        .map_err(|error| map_database_error("target verifier lookup", error))?;
        Ok::<ConfigurationEligibilitySnapshot, PortableConfigApplyError>(
            ConfigurationEligibilitySnapshot {
                tables,
                key_verifiers: rows.into_iter().map(|row| row.api_key_hash).collect(),
            },
        )
    }};
}

macro_rules! insert_graph {
    ($connection:expr, $graph:expr) => {{
    let connection = &mut *$connection;
    let graph = $graph;
    check_failpoint("providers")?;
    for row in &graph.providers {
        insert!(connection, "provider insert", "INSERT INTO provider (id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at,balance_query_config_json) VALUES ($1,$2,$3,$4,0,NULL,$5,$5,$6)", [BigInt,BigInt,Text,Text,BigInt,Nullable<Text>], [row.id,row.version_id,&row.provider_key,&row.name,row.created_at,row.balance_query_config_json.as_deref()]);
    }
    check_failpoint("sources")?;
    for row in &graph.sources {
        insert!(connection, "source root insert", "INSERT INTO upstream_source (id,provider_id,current_version_id,wire_family,profile_type,revision,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,0,NULL,$6,$6)", [BigInt,BigInt,BigInt,Text,Text,BigInt], [row.id,row.provider_id,row.version_id,&row.wire_family,&row.profile_type,row.created_at]);
        insert!(connection, "source version insert", "INSERT INTO upstream_source_version (id,source_id,version_no,is_enabled,reported_cost_profile,base_url,use_proxy,chat_completions_enabled,chat_completions_path_override,embeddings_enabled,embeddings_path_override,rerank_enabled,rerank_path_override,created_at) VALUES ($1,$2,1,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)", [BigInt,BigInt,Bool,Text,Text,Bool,Nullable<Bool>,Nullable<Text>,Nullable<Bool>,Nullable<Text>,Nullable<Bool>,Nullable<Text>,BigInt], [row.version_id,row.id,row.is_enabled,&row.reported_cost_profile,&row.base_url,row.use_proxy,row.chat_completions_enabled,row.chat_completions_path_override.as_deref(),row.embeddings_enabled,row.embeddings_path_override.as_deref(),row.rerank_enabled,row.rerank_path_override.as_deref(),row.created_at]);
    }
    for row in &graph.providers {
        insert!(connection, "provider version insert", "INSERT INTO provider_version (id,provider_id,version_no,name,is_enabled,credential_selection_mode,default_source_id,created_at) VALUES ($1,$2,1,$3,$4,$5,$6,$7)", [BigInt,BigInt,Text,Bool,Text,Nullable<BigInt>,BigInt], [row.version_id,row.id,&row.name,row.is_enabled,&row.credential_selection_mode,row.default_source_id,row.created_at]);
    }
    check_failpoint("provider_credentials")?;
    for row in &graph.provider_credentials {
        let secret = &row.encrypted_secret;
        insert!(connection, "provider credential insert", "INSERT INTO provider_credential (id,provider_id,description,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,NULL,$12,$12)", [BigInt,BigInt,Nullable<Text>,Text,Text,Binary,Binary,Integer,Text,Text,Bool,BigInt], [row.id,row.provider_id,row.description.as_deref(),&row.key_prefix,&row.key_last4,secret.ciphertext(),secret.nonce(),secret.format_version(),secret.key_fingerprint(),&row.secret_hmac,row.is_enabled,row.created_at]);
    }
    check_failpoint("rate_cards")?;
    for row in &graph.rate_cards {
        insert!(connection, "rate card insert", "INSERT INTO rate_card (id,name_key,name,description,model_kind,currency_code,archived_at,revision,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,0,$8,$8)", [BigInt,Text,Text,Nullable<Text>,Text,Text,Nullable<BigInt>,BigInt], [row.id,&row.name_key,&row.name,row.description.as_deref(),&row.model_kind,&row.currency_code,row.archived_at,row.created_at]);
    }
    for row in &graph.rate_versions {
        let pricing_schema_version = i16::try_from(row.pricing_schema_version)
            .map_err(|_| PortableConfigApplyError::GraphInvalid)?;
        insert!(connection, "rate version insert", "INSERT INTO rate_card_version (id,rate_card_id,version_no,effective_from,pricing_schema_version,pricing_payload,payload_hash,cancelled_at,cancellation_reason,created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,NULL,NULL,$8)", [BigInt,BigInt,BigInt,BigInt,SmallInt,Text,Binary,BigInt], [row.id,row.rate_card_id,row.version_no,row.effective_from,pricing_schema_version,&row.pricing_payload,row.payload_hash.as_slice(),row.created_at]);
    }
    check_failpoint("physical_models")?;
    for row in &graph.physical_models {
        insert!(connection, "model root insert", "INSERT INTO model (id,provider_id,current_version_id,current_public_name,model_kind,billing_mode,current_rate_card_id,revision,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,0,NULL,$8,$8)", [BigInt,BigInt,BigInt,Text,Text,Text,Nullable<BigInt>,BigInt], [row.id,row.provider_id,row.version_id,&row.public_name,&row.model_kind,&row.billing_mode,row.current_rate_card_id,row.created_at]);
        insert!(connection, "model version insert", "INSERT INTO model_version (id,model_id,provider_id,version_no,public_name,upstream_model_name,source_selection_mode,is_enabled,direct_access_enabled,created_at) VALUES ($1,$2,$3,1,$4,$5,$6,$7,$8,$9)", [BigInt,BigInt,BigInt,Text,Text,Text,Bool,Bool,BigInt], [row.version_id,row.id,row.provider_id,&row.public_name,&row.upstream_model_name,&row.source_selection_mode,row.is_enabled,row.direct_access_enabled,row.created_at]);
    }
    for row in &graph.source_bindings {
        insert!(connection, "source binding insert", "INSERT INTO model_version_source_binding (model_version_id,provider_id,source_id,is_default) VALUES ($1,$2,$3,$4)", [BigInt,BigInt,BigInt,Bool], [row.model_version_id,row.provider_id,row.source_id,row.is_default]);
    }
    check_failpoint("logical_models")?;
    for row in &graph.logical_models {
        insert!(connection, "logical root insert", "INSERT INTO logical_model (id,current_version_id,current_public_name,model_kind,description,revision,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,0,NULL,$6,$6)", [BigInt,BigInt,Text,Text,Nullable<Text>,BigInt], [row.id,row.version_id,&row.public_name,&row.model_kind,row.description.as_deref(),row.created_at]);
        insert!(connection, "logical version insert", "INSERT INTO logical_model_version (id,logical_model_id,version_no,public_name,target_model_id,is_enabled,created_at) VALUES ($1,$2,1,$3,$4,$5,$6)", [BigInt,BigInt,Text,BigInt,Bool,BigInt], [row.version_id,row.id,&row.public_name,row.target_model_id,row.is_enabled,row.created_at]);
    }
    check_failpoint("patch_variants")?;
    for row in &graph.patch_variants {
        let rules_schema_version = i16::try_from(row.rules_schema_version)
            .map_err(|_| PortableConfigApplyError::GraphInvalid)?;
        insert!(connection, "patch root insert", "INSERT INTO request_patch_variant (id,source_id,model_id,current_version_id,current_suffix,revision,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,0,NULL,$6,$6)", [BigInt,BigInt,Nullable<BigInt>,BigInt,Nullable<Text>,BigInt], [row.id,row.source_id,row.model_id,row.version_id,row.suffix.as_deref(),row.created_at]);
        insert!(connection, "patch version insert", "INSERT INTO request_patch_variant_version (id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at) VALUES ($1,$2,1,$3,$4,$5,$6,$7,$8,$9)", [BigInt,BigInt,Nullable<Text>,Bool,Bool,SmallInt,Text,Binary,BigInt], [row.version_id,row.id,row.suffix.as_deref(),row.is_enabled,row.expose_in_models,rules_schema_version,&row.rules_payload,row.payload_hash.as_slice(),row.created_at]);
    }
    check_failpoint("pricing_adjustments")?;
    for row in &graph.pricing_adjustments {
        insert!(connection, "pricing adjustment insert", "INSERT INTO pricing_adjustment (id,model_id,name,description,factor_ppm,starts_at,ends_at,stopped_at,created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)", [BigInt,BigInt,Text,Nullable<Text>,BigInt,BigInt,BigInt,Nullable<BigInt>,BigInt], [row.id,row.model_id,&row.name,row.description.as_deref(),row.factor_ppm,row.starts_at,row.ends_at,row.stopped_at,row.created_at]);
    }
    check_failpoint("api_keys")?;
    for row in &graph.api_keys {
        insert!(connection, "api key root insert", "INSERT INTO api_key (id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES ($1,$2,$3,$4,0,NULL,$5,$5)", [BigInt,BigInt,Text,Nullable<Text>,BigInt], [row.id,row.version_id,&row.name,row.description.as_deref(),row.created_at]);
        insert!(connection, "api key version insert", "INSERT INTO api_key_version (id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES ($1,$2,1,$3,TRUE,$4,'ALLOW',NULL,NULL,NULL,NULL,NULL,$5)", [BigInt,BigInt,Text,Nullable<BigInt>,BigInt], [row.version_id,row.id,&row.name,row.expires_at,row.created_at]);
        let (ciphertext, nonce, format_version, fingerprint) = match &row.secret { Some(secret) => (Some(secret.ciphertext()), Some(secret.nonce()), Some(secret.format_version()), Some(secret.key_fingerprint())), None => (None,None,None,None) };
        insert!(connection, "api key credential insert", "INSERT INTO api_key_credential (id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,NULL)", [BigInt,BigInt,Text,Text,Text,Nullable<Binary>,Nullable<Binary>,Nullable<Integer>,Nullable<Text>,BigInt], [row.credential_id,row.id,&row.api_key_hash,&row.key_prefix,&row.key_last4,ciphertext,nonce,format_version,fingerprint,row.created_at]);
        let currency = match row.credit_account.currency { cyder_domain::credit::AccountCurrency::Cny => "CNY", cyder_domain::credit::AccountCurrency::Usd => "USD" };
        insert!(connection, "credit account insert", "INSERT INTO credit_account (id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at) VALUES ($1,$2,$3,'OPEN',0,$4,$4,NULL)", [BigInt,BigInt,Text,BigInt], [row.credit_account.id,row.id,currency,row.credit_account.created_at]);
        insert!(connection, "credit balance insert", "INSERT INTO credit_balance_projection (credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES ($1,0,0,0,0,$2)", [BigInt,BigInt], [row.credit_account.id,row.credit_account.created_at]);
    }
    Ok::<(), PortableConfigApplyError>(())
    }};
}

fn validate_graph(graph: &PortableConfigApplyGraph) -> Result<(), PortableConfigApplyError> {
    if graph.source_resource_schema_version != 2
        || graph.exported_at < 0
        || graph.apply_now < graph.exported_at
        || parse_digest(&graph.package_digest).is_err()
        || graph.target_configuration_tables.len() != CONFIGURATION_REGISTRY_TABLES.len()
        || graph
            .target_configuration_tables
            .iter()
            .zip(CONFIGURATION_REGISTRY_TABLES)
            .any(|((table, count), expected)| table != expected || *count != 0)
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }
    let expected = SafeInsertSummary {
        providers: graph.providers.len() as u64,
        sources: graph.sources.len() as u64,
        provider_credentials: graph.provider_credentials.len() as u64,
        physical_models: graph.physical_models.len() as u64,
        source_bindings: graph.source_bindings.len() as u64,
        logical_models: graph.logical_models.len() as u64,
        patch_variants: graph.patch_variants.len() as u64,
        patch_rules: graph.patch_variants.iter().map(|row| row.rule_count).sum(),
        rate_cards: graph.rate_cards.len() as u64,
        rate_versions: graph.rate_versions.len() as u64,
        price_bands: graph.counts.price_bands,
        price_items: graph.counts.price_items,
        time_windows: graph.counts.time_windows,
        model_rate_card_bindings: graph
            .physical_models
            .iter()
            .filter(|row| row.current_rate_card_id.is_some())
            .count() as u64,
        pricing_adjustments: graph.pricing_adjustments.len() as u64,
        api_keys: graph.api_keys.len() as u64,
        skipped_existing: graph.counts.skipped_existing,
        skipped_expired: graph.counts.skipped_expired,
    };
    if graph.counts != expected
        || graph.source_module_summary.api_keys
            != graph
                .counts
                .api_keys
                .checked_add(graph.counts.skipped_existing)
                .and_then(|count| count.checked_add(graph.counts.skipped_expired))
                .ok_or(PortableConfigApplyError::GraphInvalid)?
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }
    let expected_modules = SafeModuleSummary {
        providers: expected.providers,
        sources: expected.sources,
        provider_credentials: expected.provider_credentials,
        physical_models: expected.physical_models,
        source_bindings: expected.source_bindings,
        logical_models: expected.logical_models,
        patch_variants: expected.patch_variants,
        patch_rules: expected.patch_rules,
        rate_cards: expected.rate_cards,
        rate_versions: expected.rate_versions,
        price_bands: expected.price_bands,
        price_items: expected.price_items,
        time_windows: expected.time_windows,
        model_rate_card_bindings: expected.model_rate_card_bindings,
        pricing_adjustments: expected.pricing_adjustments,
        api_keys: graph.source_module_summary.api_keys,
    };
    if graph.source_module_summary != expected_modules {
        return Err(PortableConfigApplyError::GraphInvalid);
    }
    let mut ids = BTreeSet::new();
    for id in all_ids(graph) {
        if id <= 0 || !ids.insert(id) {
            return Err(PortableConfigApplyError::GraphInvalid);
        }
    }
    if graph
        .providers
        .iter()
        .filter_map(|row| row.balance_query_config_json.as_deref())
        .any(
            |value| match serde_json::from_str::<ProviderBalanceQueryConfig>(value) {
                Ok(config) => config.validate().is_err(),
                Err(_) => true,
            },
        )
        || graph.provider_credentials.iter().any(|row| {
            row.encrypted_secret.nonce().len() != 24 || !is_lower_hex_64(&row.secret_hmac)
        })
        || graph.api_keys.iter().any(|row| {
            row.credit_account.api_key_id != row.id
                || !is_lower_hex_64(&row.api_key_hash)
                || row
                    .secret
                    .as_ref()
                    .is_some_and(|secret| secret.nonce().len() != 24)
        })
        || graph
            .target_key_verifiers
            .iter()
            .any(|value| !is_lower_hex_64(value))
    {
        return Err(PortableConfigApplyError::GraphInvalid);
    }
    Ok(())
}

fn all_ids(graph: &PortableConfigApplyGraph) -> Vec<i64> {
    graph
        .providers
        .iter()
        .flat_map(|row| [row.id, row.version_id])
        .chain(graph.provider_credentials.iter().map(|row| row.id))
        .chain(
            graph
                .sources
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .physical_models
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .logical_models
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(
            graph
                .patch_variants
                .iter()
                .flat_map(|row| [row.id, row.version_id]),
        )
        .chain(graph.rate_cards.iter().map(|row| row.id))
        .chain(graph.rate_versions.iter().map(|row| row.id))
        .chain(graph.pricing_adjustments.iter().map(|row| row.id))
        .chain(graph.api_keys.iter().flat_map(|row| {
            [
                row.id,
                row.version_id,
                row.credential_id,
                row.credit_account.id,
            ]
        }))
        .collect()
}

fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn map_database_error(operation: &str, error: DieselError) -> PortableConfigApplyError {
    match &error {
        DieselError::DatabaseError(
            DatabaseErrorKind::UniqueViolation | DatabaseErrorKind::SerializationFailure,
            _,
        ) => PortableConfigApplyError::ConcurrentConflict,
        _ if error.to_string().to_ascii_lowercase().contains("locked")
            || error.to_string().to_ascii_lowercase().contains("busy") =>
        {
            PortableConfigApplyError::ConcurrentConflict
        }
        _ => PortableConfigApplyError::Persistence(PersistenceError::DatabaseFatal(Some(format!(
            "portable config {operation} failed: {error}"
        )))),
    }
}

pub async fn apply(
    database: &DatabaseRuntime,
    graph: PortableConfigApplyGraph,
) -> Result<PortableConfigApplyResult, PortableConfigApplyError> {
    apply_with_commit_hook(database, graph, || {}).await
}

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
                    RuntimeConnection::Postgres(conn) => apply_transaction!(
                        &mut **conn,
                        graph,
                        "BEGIN ISOLATION LEVEL SERIALIZABLE",
                        commit_hook
                    ),
                    RuntimeConnection::Sqlite(conn) => {
                        apply_transaction!(&mut **conn, graph, "BEGIN IMMEDIATE", commit_hook)
                    }
                }
            })
        })
        .await
}
