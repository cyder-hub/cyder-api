//! R10.2 request, usage, cost, USD, metric, and analysis projections.
//!
//! Request rows are always the cardinality driver. Component rows are reduced
//! before they are joined to a request so a request with hosted tools still
//! contributes exactly one request to pagination and statistics.

mod self_records;
mod self_wallet_pricing;
pub use self_records::{
    UserRequestFilterOptionV1, UserRequestFilterOptionsV1, UserRequestFiltersV1, UserRequestPageV1,
    UserRequestRawV1, UserRequestReadCursorV1,
};
pub use self_wallet_pricing::{UserWalletPricingComponentV1, UserWalletPricingLineV1};

use std::collections::BTreeMap;

use cyder_domain::canonical::ContentDigest;
use cyder_domain::cost::accounting::{CostAttribution, RetainedAccountingPolicy};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Bool, Nullable, Text},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    error::PersistenceError,
    fx_rate::{FxRateRepository, FxRateRepositoryError},
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    statistics::statistics_epoch,
};
use cyder_domain::api_key::{ApiKeyQuotaRollup, ApiKeyQuotaWindowKind, ApiKeyRollupBaseline};

const MAX_PAGE_SIZE: i64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCursorV2 {
    pub received_at: i64,
    pub record_id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestReadBoundaryV2 {
    pub cutoff: RequestCursorV2,
    pub after: Option<RequestCursorV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCostSummaryV2 {
    pub rating_status: Option<String>,
    pub component_count: i64,
    pub unknown_component_count: i64,
    /// Present only when every known component has the same source currency.
    pub single_source_currency: Option<String>,
    pub known_source_amount_picos: Option<i64>,
    pub known_source_amount_picos_exact: Option<String>,
    pub usd_amount_picos: Option<i64>,
    pub usd_amount_picos_exact: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestSummaryV2 {
    pub record_id: i64,
    pub request_id: String,
    pub api_key_id: i64,
    pub api_key_name: String,
    pub operation: String,
    pub status: String,
    pub terminal_stage: String,
    pub visibility: String,
    pub error_code: Option<String>,
    pub requested_model_name: String,
    /// Current public name of the Logical Model the caller addressed, when the
    /// request was resolved through one.
    pub logical_model_name: Option<String>,
    /// Public name of the physical model that actually served the request.
    pub physical_model_name: Option<String>,
    /// Upstream model name sent to the Provider; absent until execution.
    pub upstream_model_name: Option<String>,
    pub received_at: i64,
    pub total_duration_ms: i64,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub request_count: i64,
    pub usage_completeness: Option<String>,
    pub usage_finality: Option<String>,
    pub known_input_tokens: Option<i64>,
    pub known_cache_read_input_tokens: Option<i64>,
    pub known_output_tokens: Option<i64>,
    pub known_input_images: Option<i64>,
    pub known_output_images: Option<i64>,
    pub known_token_lower_bound: Option<i64>,
    pub unknown_usage_count: i64,
    pub settlement_status: Option<String>,
    pub diagnostic: Option<RequestDiagnosticOriginV2>,
    pub cost: RequestCostSummaryV2,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDiagnosticOriginV2 {
    pub source: String,
    pub entry_kind: String,
    pub case_id: String,
    pub template_version: i64,
    pub step_ordinal: i64,
    pub channel_type: String,
    pub api_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestPageV2 {
    pub items: Vec<RequestSummaryV2>,
    pub next: Option<RequestCursorV2>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestListFiltersV2 {
    pub operations: Option<crate::statistics::StatisticsOperationsRecordSelection>,
    pub request_source: Option<String>,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub api_key_id: Option<i64>,
    pub user_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub channel_type: Option<String>,
    pub api_id: Option<String>,
    pub provider_credential_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<String>,
    pub requested_model_variant: Option<String>,
    pub operation: Option<String>,
    pub status: Option<String>,
    pub downstream_protocol: Option<String>,
    pub visibility: Option<String>,
    pub error_code: Option<String>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub known_token_lower_bound_min: Option<i64>,
    pub known_token_lower_bound_max: Option<i64>,
    pub transform_outcome: Option<String>,
    pub transform_segment: Option<String>,
    pub transform_issue_outcome: Option<String>,
    pub transform_action: Option<String>,
    pub transform_reason_code: Option<String>,
    pub transform_failure_origin: Option<String>,
    pub transform_failure_origin_is_null: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestNumberedPageV2 {
    pub items: Vec<RequestSummaryV2>,
    pub page: i64,
    pub page_size: i64,
    pub total: i64,
    pub snapshot_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCostComponentV2 {
    pub component_ordinal: i64,
    pub component_role: String,
    pub provider_id: i64,
    pub model_id: i64,
    pub rating_status: String,
    pub source_currency_code: Option<String>,
    pub source_amount_picos: Option<i64>,
    /// Exact valuation text; retained FREE zeroes are not known valuations.
    pub valuation_amount_picos: Option<String>,
    pub valuation_applicable: bool,
    pub usd_amount_picos: Option<i64>,
    pub wallet_debit_enabled: bool,
    pub cost_attribution: CostAttribution,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub rate_card_schema_version: Option<i64>,
    pub price_profile: Option<String>,
    pub schedule: Option<RequestCostScheduleRefV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestWalletDebitV1 {
    pub account_currency_code: String,
    pub amount_picos: String,
    /// Allocations are shown only when they reconcile to the ledger debit.
    pub components: Vec<RequestWalletDebitComponentV1>,
    pub breakdown_complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestWalletDebitComponentV1 {
    pub component_ordinal: i64,
    pub amount_picos: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestUsdProjectionV3 {
    pub amount_kind: String,
    pub schema_version: i64,
    pub source_coverage: String,
    pub usd_amount_picos: Option<String>,
    pub components: Vec<RequestUsdComponentV3>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestUsdComponentV3 {
    pub component_ordinal: i64,
    pub source_currency_code: Option<String>,
    pub source_amount_picos: Option<String>,
    pub usd_amount_picos: Option<String>,
    pub missing_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCostScheduleRefV1 {
    pub schedule_id: i64,
    pub version_id: i64,
    pub digest: String,
    pub matched: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestUsageQuantityV2 {
    pub component_ordinal: i64,
    pub quantity_ordinal: i64,
    pub measure: String,
    pub direction: String,
    pub modality: String,
    pub cache_kind: String,
    pub purpose: String,
    pub observation_scope: String,
    pub accounting_role: String,
    pub availability: String,
    pub quantity: Option<i64>,
    pub source: Option<String>,
    pub unknown_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestImageResultV2 {
    pub component_ordinal: i64,
    pub result_ordinal: i64,
    pub result_id: String,
    pub result_class: String,
    pub source: String,
    pub projected: bool,
    pub width: Option<i64>,
    pub width_source: Option<String>,
    pub height: Option<i64>,
    pub height_source: Option<String>,
    pub resolution_namespace: Option<String>,
    pub resolution_value: Option<String>,
    pub resolution_source: Option<String>,
    pub quality_namespace: Option<String>,
    pub quality_value: Option<String>,
    pub quality_source: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCreditSettlementV2 {
    pub status: String,
    pub credit_account_id: Option<i64>,
    pub account_currency_code: Option<String>,
    pub converted_amount_picos: Option<i64>,
    pub unknown_exposure_added: bool,
    pub failure_reason: Option<String>,
    pub components: Vec<RequestCreditSettlementComponentV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCreditSettlementComponentV2 {
    pub component_ordinal: i64,
    pub source_currency_code: Option<String>,
    pub source_amount_picos: Option<i64>,
    pub account_currency_code: Option<String>,
    pub converted_amount_picos: Option<i64>,
    pub issue_code: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCostIssueV2 {
    pub component_ordinal: i64,
    pub issue_ordinal: i64,
    pub code: String,
    pub detail: Option<String>,
}

/// One priced selector line of a rated component: the observed quantity, the
/// Rate Card unit price it was quoted against, and the resulting amount.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCostLineV2 {
    pub component_ordinal: i64,
    pub line_ordinal: i64,
    pub selector_kind: String,
    pub measure: Option<String>,
    pub direction: Option<String>,
    pub modality: Option<String>,
    pub cache_kind: Option<String>,
    pub purpose: Option<String>,
    pub observation_scope: Option<String>,
    pub quantity: i64,
    pub pricing_quantity: i64,
    pub unit_amount_picos: i64,
    pub unit_amount_picos_exact: String,
    pub amount_picos: i64,
    pub amount_picos_exact: String,
    pub unit_price_source: String,
    pub image_result_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDiagnosticV2 {
    pub ordinal: i64,
    pub code: String,
    pub component_ordinal: Option<i64>,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestStatV2 {
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SystemOverviewV2 {
    pub provider_count: i64,
    pub enabled_provider_count: i64,
    pub model_count: i64,
    pub enabled_model_count: i64,
    pub provider_credential_count: i64,
    pub enabled_provider_credential_count: i64,
    pub api_key_count: i64,
    pub enabled_api_key_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProviderRuntimeV2 {
    pub provider_id: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub last_request_at: Option<i64>,
    pub last_error_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsageMetricV2 {
    pub measure: String,
    pub direction: String,
    pub modality: String,
    pub cache_kind: String,
    pub purpose: String,
    pub accounting_scope: String,
    pub known_quantity_sum: i64,
    pub known_count: i64,
    pub unknown_count: i64,
    pub partial_fact_count: i64,
    pub non_final_fact_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardPeriodRequestMinuteV2 {
    pub bucket_start_ms: i64,
    pub request_count: i64,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardPeriodUsageMinuteV2 {
    pub bucket_start_ms: i64,
    pub measure: String,
    pub direction: String,
    pub modality: String,
    pub cache_kind: String,
    pub purpose: String,
    pub accounting_role: String,
    pub known_quantity_sum: i64,
    pub known_count: i64,
    pub unknown_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardPeriodCostMinuteV2 {
    pub bucket_start_ms: i64,
    pub currency_code: String,
    pub amount_picos: i64,
    pub request_count: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DashboardPeriodUsageFactsV2 {
    pub fact_count: i64,
    pub complete_count: i64,
    pub partial_count: i64,
    pub non_final_count: i64,
    pub request_count_sum: i64,
    pub request_count_known: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardPeriodTopCountV2 {
    pub provider_id: i64,
    pub provider_name: String,
    pub model_id: i64,
    pub model_name: String,
    pub value: i64,
    pub request_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardPeriodTopCostV2 {
    pub provider_id: i64,
    pub provider_name: String,
    pub model_id: i64,
    pub model_name: String,
    pub currency_code: String,
    pub amount_picos: i64,
    pub request_count: i64,
    pub usd_amount_picos: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetricIngestOutcomeV2 {
    Inserted,
    Existing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MetricRepairDeleteV2 {
    pub request_count: i64,
    pub deleted_ingest_markers: usize,
    pub deleted_request_rollups: usize,
    pub deleted_usage_rollups: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdComponentInputV2 {
    pub component_ordinal: i64,
    pub source_currency_code: Option<String>,
    pub source_amount_picos: Option<i64>,
    pub fx_rate_fact_id: Option<i64>,
    pub fx_numerator: Option<i64>,
    pub fx_denominator: Option<i64>,
    pub usd_amount_picos: Option<i64>,
    pub missing_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdProjectionInputV2 {
    pub request_record_id: i64,
    pub source_coverage: String,
    pub usd_amount_picos: Option<i64>,
    pub input_fingerprint: Vec<u8>,
    pub canonical_sha256: Vec<u8>,
    pub capture_source: String,
    pub created_at: i64,
    pub components: Vec<UsdComponentInputV2>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsdBackfillCursorV2 {
    pub created_at: i64,
    pub request_record_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdBackfillRunStateV2 {
    pub run_id: String,
    pub status: String,
    pub upper: UsdBackfillCursorV2,
    pub cursor: Option<UsdBackfillCursorV2>,
    pub scanned_count: i64,
    pub succeeded_count: i64,
    pub skipped_count: i64,
    pub failed_count: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub error_code: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsdBackfillCandidateV2 {
    pub request_record_id: i64,
    pub cost_created_at: i64,
}

#[derive(QueryableByName)]
struct RequestSummaryRow {
    #[diesel(sql_type = BigInt)]
    total_count: i64,
    #[diesel(sql_type = BigInt)]
    record_id: i64,
    #[diesel(sql_type = Text)]
    request_id: String,
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = Text)]
    api_key_name: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Text)]
    terminal_stage: String,
    #[diesel(sql_type = Text)]
    visibility: String,
    #[diesel(sql_type = Nullable<Text>)]
    error_code: Option<String>,
    #[diesel(sql_type = Text)]
    requested_model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    logical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    physical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    upstream_model_name: Option<String>,
    #[diesel(sql_type = BigInt)]
    received_at: i64,
    #[diesel(sql_type = BigInt)]
    total_duration_ms: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_response_body_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    first_token_after_ms: Option<i64>,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = Nullable<Text>)]
    usage_completeness: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    usage_finality: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_input_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_cache_read_input_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_output_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_input_images: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_output_images: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_token_lower_bound: Option<i64>,
    #[diesel(sql_type = BigInt)]
    unknown_usage_count: i64,
    #[diesel(sql_type = Nullable<Text>)]
    settlement_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    rating_status: Option<String>,
    #[diesel(sql_type = BigInt)]
    component_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_component_count: i64,
    #[diesel(sql_type = Nullable<Text>)]
    single_source_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_source: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_entry_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_case_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    diagnostic_template_version: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    diagnostic_step_ordinal: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_channel_type: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    diagnostic_api_id: Option<String>,
}

#[derive(QueryableByName)]
struct CostComponentRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Text)]
    component_role: String,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    rating_status: String,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    rate_card_schema_version: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    price_profile: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    schedule_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    schedule_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<Binary>)]
    schedule_sha256: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Bool>)]
    schedule_matched: Option<bool>,
}

#[derive(QueryableByName)]
struct CostIssueRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    issue_ordinal: i64,
    #[diesel(sql_type = Text)]
    code: String,
    #[diesel(sql_type = Nullable<Text>)]
    detail: Option<String>,
}

#[derive(QueryableByName)]
struct CostLineRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    line_ordinal: i64,
    #[diesel(sql_type = Text)]
    selector_kind: String,
    #[diesel(sql_type = Nullable<Text>)]
    measure: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    direction: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    modality: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    cache_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    purpose: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    observation_scope: Option<String>,
    #[diesel(sql_type = BigInt)]
    quantity: i64,
    #[diesel(sql_type = BigInt)]
    pricing_quantity: i64,
    #[diesel(sql_type = BigInt)]
    unit_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = Text)]
    unit_price_source: String,
    #[diesel(sql_type = Nullable<Text>)]
    image_result_id: Option<String>,
}

#[derive(QueryableByName)]
struct UsageQuantityRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    quantity_ordinal: i64,
    #[diesel(sql_type = Text)]
    measure: String,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    modality: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    purpose: String,
    #[diesel(sql_type = Text)]
    observation_scope: String,
    #[diesel(sql_type = Text)]
    accounting_role: String,
    #[diesel(sql_type = Text)]
    availability: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    quantity: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    source: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    unknown_reason: Option<String>,
}

#[derive(QueryableByName)]
struct ImageResultRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    result_ordinal: i64,
    #[diesel(sql_type = Text)]
    result_id: String,
    #[diesel(sql_type = Text)]
    result_class: String,
    #[diesel(sql_type = Text)]
    source: String,
    #[diesel(sql_type = Bool)]
    projected: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    width: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    width_source: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    height: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    height_source: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    resolution_namespace: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    resolution_value: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    resolution_source: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    quality_namespace: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    quality_value: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    quality_source: Option<String>,
}

#[derive(QueryableByName)]
struct SettlementRow {
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    credit_account_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    converted_amount_picos: Option<i64>,
    #[diesel(sql_type = Bool)]
    unknown_exposure_added: bool,
    #[diesel(sql_type = Nullable<Text>)]
    failure_reason: Option<String>,
}

#[derive(QueryableByName)]
struct SettlementComponentRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    converted_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    issue_code: Option<String>,
}

#[derive(QueryableByName)]
struct WalletDebitRow {
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = Text)]
    account_currency_code: String,
}

#[derive(QueryableByName)]
struct WalletDebitAllocationRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
}

#[derive(QueryableByName)]
struct DiagnosticRow {
    #[diesel(sql_type = BigInt)]
    ordinal: i64,
    #[diesel(sql_type = Text)]
    code: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    component_ordinal: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    detail: Option<String>,
}

#[derive(QueryableByName)]
struct StatRow {
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[derive(QueryableByName)]
struct OverviewRow {
    #[diesel(sql_type = BigInt)]
    provider_count: i64,
    #[diesel(sql_type = BigInt)]
    enabled_provider_count: i64,
    #[diesel(sql_type = BigInt)]
    model_count: i64,
    #[diesel(sql_type = BigInt)]
    enabled_model_count: i64,
    #[diesel(sql_type = BigInt)]
    provider_credential_count: i64,
    #[diesel(sql_type = BigInt)]
    enabled_provider_credential_count: i64,
    #[diesel(sql_type = BigInt)]
    api_key_count: i64,
    #[diesel(sql_type = BigInt)]
    enabled_api_key_count: i64,
}

#[derive(QueryableByName)]
struct ProviderRuntimeRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_request_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_error_at: Option<i64>,
}

#[derive(QueryableByName)]
struct UsageMetricRow {
    #[diesel(sql_type = Text)]
    measure: String,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    modality: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    purpose: String,
    #[diesel(sql_type = Text)]
    accounting_scope: String,
    #[diesel(sql_type = BigInt)]
    known_quantity_sum: i64,
    #[diesel(sql_type = BigInt)]
    known_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_count: i64,
    #[diesel(sql_type = BigInt)]
    partial_fact_count: i64,
    #[diesel(sql_type = BigInt)]
    non_final_fact_count: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodRequestMinuteRow {
    #[diesel(sql_type = BigInt)]
    bucket_start_ms: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    success_count: i64,
    #[diesel(sql_type = BigInt)]
    error_count: i64,
    #[diesel(sql_type = BigInt)]
    cancelled_count: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodUsageMinuteRow {
    #[diesel(sql_type = BigInt)]
    bucket_start_ms: i64,
    #[diesel(sql_type = Text)]
    measure: String,
    #[diesel(sql_type = Text)]
    direction: String,
    #[diesel(sql_type = Text)]
    modality: String,
    #[diesel(sql_type = Text)]
    cache_kind: String,
    #[diesel(sql_type = Text)]
    purpose: String,
    #[diesel(sql_type = Text)]
    accounting_role: String,
    #[diesel(sql_type = BigInt)]
    known_quantity_sum: i64,
    #[diesel(sql_type = BigInt)]
    known_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_count: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodCostMinuteRow {
    #[diesel(sql_type = BigInt)]
    bucket_start_ms: i64,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodUsageFactsRow {
    #[diesel(sql_type = BigInt)]
    fact_count: i64,
    #[diesel(sql_type = BigInt)]
    complete_count: i64,
    #[diesel(sql_type = BigInt)]
    partial_count: i64,
    #[diesel(sql_type = BigInt)]
    non_final_count: i64,
    #[diesel(sql_type = BigInt)]
    request_count_sum: i64,
    #[diesel(sql_type = BigInt)]
    request_count_known: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodTopCountRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    provider_name: String,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = BigInt)]
    value: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
}

#[derive(QueryableByName)]
struct DashboardPeriodTopCostRow {
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = Text)]
    provider_name: String,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct ApiKeyTimeRow {
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = BigInt)]
    received_at: i64,
}

#[derive(QueryableByName)]
struct QuotaRow {
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = BigInt)]
    request_count: i64,
    #[diesel(sql_type = BigInt)]
    known_token_lower_bound: i64,
    #[diesel(sql_type = BigInt)]
    token_usage_gap_count: i64,
}

#[derive(QueryableByName)]
struct FingerprintRow {
    #[diesel(sql_type = Binary)]
    input_fingerprint: Vec<u8>,
}

#[derive(QueryableByName)]
struct BackfillRow {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    cost_created_at: i64,
}

#[derive(QueryableByName)]
struct UsdSourceRow {
    #[diesel(sql_type = BigInt)]
    pricing_at: i64,
    #[diesel(sql_type = Binary)]
    cost_input_fingerprint: Vec<u8>,
    #[diesel(sql_type = Binary)]
    cost_canonical_sha256: Vec<u8>,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct WalletUsdHeaderRow {
    #[diesel(sql_type = BigInt)]
    pricing_at: i64,
    #[diesel(sql_type = Binary)]
    cost_input_fingerprint: Vec<u8>,
    #[diesel(sql_type = Binary)]
    cost_canonical_sha256: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    settlement_schema_version: i64,
    #[diesel(sql_type = BigInt)]
    settlement_api_key_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    settlement_credit_account_id: Option<i64>,
    #[diesel(sql_type = Text)]
    settlement_status: String,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    settled_amount_picos: Option<i64>,
    #[diesel(sql_type = Bool)]
    unknown_exposure_added: bool,
    #[diesel(sql_type = Nullable<Text>)]
    failure_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    settlement_created_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_credit_account_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_created_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    ledger_currency_code: Option<String>,
}

#[derive(QueryableByName)]
struct WalletUsdComponentRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    fx_kind: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    fx_rate_fact_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    fx_numerator: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    fx_denominator: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    converted_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    issue_code: Option<String>,
}

fn hash_usd_optional_i64(hash: &mut Sha256, value: Option<i64>) {
    hash.update([u8::from(value.is_some())]);
    if let Some(value) = value {
        hash.update(value.to_be_bytes());
    }
}

fn hash_usd_optional_text(hash: &mut Sha256, value: Option<&str>) {
    hash.update([u8::from(value.is_some())]);
    if let Some(value) = value {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
}

#[derive(QueryableByName)]
struct UsdVersionRow {
    #[diesel(sql_type = BigInt)]
    schema_version: i64,
}

#[derive(QueryableByName)]
struct UsdProjectionReadRow {
    #[diesel(sql_type = BigInt)]
    schema_version: i64,
    #[diesel(sql_type = Text)]
    source_coverage: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct UsdComponentReadRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    missing_reason: Option<String>,
}

#[derive(QueryableByName)]
struct CursorRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    received_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    record_id: Option<i64>,
}

#[derive(QueryableByName)]
struct UsdBackfillRunRow {
    #[diesel(sql_type = Text)]
    run_id: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    scan_upper_created_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    scan_upper_request_record_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cursor_created_at: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    cursor_request_record_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    scanned_count: i64,
    #[diesel(sql_type = BigInt)]
    succeeded_count: i64,
    #[diesel(sql_type = BigInt)]
    skipped_count: i64,
    #[diesel(sql_type = BigInt)]
    failed_count: i64,
    #[diesel(sql_type = BigInt)]
    started_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    finished_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    error_code: Option<String>,
    #[diesel(sql_type = BigInt)]
    updated_at: i64,
}

impl TryFrom<UsdBackfillRunRow> for UsdBackfillRunStateV2 {
    type Error = PersistenceError;

    fn try_from(row: UsdBackfillRunRow) -> Result<Self, Self::Error> {
        let upper = row
            .scan_upper_created_at
            .zip(row.scan_upper_request_record_id)
            .map(|(created_at, request_record_id)| UsdBackfillCursorV2 {
                created_at,
                request_record_id,
            })
            .ok_or_else(|| {
                PersistenceError::InternalServerError(Some(
                    "USD backfill run is missing its scan boundary".into(),
                ))
            })?;
        let cursor = match (row.cursor_created_at, row.cursor_request_record_id) {
            (None, None) => None,
            (Some(created_at), Some(request_record_id)) => Some(UsdBackfillCursorV2 {
                created_at,
                request_record_id,
            }),
            _ => {
                return Err(PersistenceError::InternalServerError(Some(
                    "USD backfill cursor is partial".into(),
                )));
            }
        };
        Ok(Self {
            run_id: row.run_id,
            status: row.status,
            upper,
            cursor,
            scanned_count: row.scanned_count,
            succeeded_count: row.succeeded_count,
            skipped_count: row.skipped_count,
            failed_count: row.failed_count,
            started_at: row.started_at,
            finished_at: row.finished_at,
            error_code: row.error_code,
            updated_at: row.updated_at,
        })
    }
}

pub struct QueryV2Repository;

impl QueryV2Repository {
    pub async fn capture_request_boundary(
        database: &DatabaseRuntime,
    ) -> Result<Option<RequestCursorV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<CursorRow>(diesel::sql_query("SELECT received_at,record_id FROM request_record ORDER BY received_at DESC,record_id DESC LIMIT 1"), &mut **conn).await.optional().map_err(PersistenceError::from)?;
                Ok(row.and_then(|row| row.received_at.zip(row.record_id)).map(|(received_at, record_id)| RequestCursorV2 { received_at, record_id }))
            })
        })).await
    }

    pub async fn get_request(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<RequestSummaryV2, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<RequestSummaryRow>(diesel::sql_query(r#"
                    WITH component_cost AS (
                        SELECT request_record_id, COUNT(*) AS component_count,
                               SUM(CASE WHEN adjusted_subtotal_picos IS NULL THEN 1 ELSE 0 END) AS unknown_component_count,
                               SUM(CASE WHEN billing_mode <> 'FREE' THEN 1 ELSE 0 END) AS valuation_applicable_count,
                               COUNT(DISTINCT currency_code) AS currency_count,
                               MIN(currency_code) AS single_currency,
                               CAST(SUM(adjusted_subtotal_picos) AS BIGINT) AS known_amount
                          FROM cost_component GROUP BY request_record_id
                    ), usage_summary AS (
                        SELECT request_record_id,
                               CAST(SUM(CASE WHEN measure='TOKEN' AND direction='INPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_input_tokens,
                               CAST(SUM(CASE WHEN measure='TOKEN' AND direction='INPUT' AND cache_kind='READ' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_cache_read_input_tokens,
                               CAST(SUM(CASE WHEN measure='TOKEN' AND direction='OUTPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_output_tokens,
                               CAST(SUM(CASE WHEN measure='IMAGE' AND direction='INPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_input_images,
                               CAST(SUM(CASE WHEN measure='IMAGE' AND direction='OUTPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_output_images,
                               SUM(CASE WHEN availability='UNKNOWN' THEN 1 ELSE 0 END) AS unknown_usage_count
                          FROM request_usage_quantity GROUP BY request_record_id
                    )
                    SELECT CAST(1 AS BIGINT) AS total_count,r.record_id,r.request_id,r.api_key_id,kv.name AS api_key_name,r.operation,r.status,r.terminal_stage,r.visibility,r.error_code,r.requested_model_name,r.received_at,
                           lm.current_public_name AS logical_model_name,ec.public_name AS physical_model_name,ec.upstream_model_name AS upstream_model_name,
                           r.total_duration_ms,r.first_response_body_after_ms,r.first_token_after_ms,CAST(1 AS BIGINT) AS request_count,
                           u.completeness AS usage_completeness,u.finality AS usage_finality,
                           us.known_input_tokens,us.known_cache_read_input_tokens,us.known_output_tokens,us.known_input_images,us.known_output_images,
                           CASE WHEN u.request_record_id IS NULL THEN NULL ELSE u.known_token_lower_bound END AS known_token_lower_bound,
                           COALESCE(us.unknown_usage_count,0) AS unknown_usage_count,
                           s.status AS settlement_status,f.status AS rating_status,
                           COALESCE(cc.component_count,0) AS component_count,COALESCE(cc.unknown_component_count,0) AS unknown_component_count,
                           CASE WHEN cc.currency_count=1 THEN cc.single_currency END AS single_source_currency,
                           CASE WHEN cc.currency_count=1 AND cc.unknown_component_count=0 THEN cc.known_amount END AS known_source_amount_picos,
                           CASE WHEN cc.valuation_applicable_count>0 THEN usd.usd_amount_picos END AS usd_amount_picos,
                           dc.source AS diagnostic_source,dc.entry_kind AS diagnostic_entry_kind,dc.case_id AS diagnostic_case_id,
                           dc.template_version AS diagnostic_template_version,dc.step_ordinal AS diagnostic_step_ordinal,
                           dc.channel_type AS diagnostic_channel_type,dc.api_id AS diagnostic_api_id
                      FROM request_record r
                      JOIN api_key_version kv ON kv.id=r.api_key_version_id AND kv.api_key_id=r.api_key_id
                 LEFT JOIN logical_model lm ON lm.id=r.logical_model_id
                 LEFT JOIN request_execution_component ec ON ec.request_record_id=r.record_id AND ec.component_role='PRIMARY'
                 LEFT JOIN request_usage_fact u ON u.request_record_id=r.record_id
                 LEFT JOIN usage_summary us ON us.request_record_id=r.record_id
                 LEFT JOIN cost_fact f ON f.request_record_id=r.record_id
                 LEFT JOIN component_cost cc ON cc.request_record_id=r.record_id
                 LEFT JOIN credit_settlement s ON s.request_record_id=r.record_id
                 LEFT JOIN cost_usd_fact usd ON usd.request_record_id=r.record_id AND usd.amount_kind='VALUATION'
                 LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id
                     WHERE r.request_id=$1
                "#).bind::<Text,_>(&request_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(map_request_summary(row))
            })
        })).await
    }
    pub async fn system_overview(
        database: &DatabaseRuntime,
    ) -> Result<SystemOverviewV2, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<OverviewRow>(diesel::sql_query("SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS provider_count,(SELECT COUNT(*) FROM provider p JOIN provider_version v ON v.id=p.current_version_id WHERE p.deleted_at IS NULL AND v.is_enabled=TRUE) AS enabled_provider_count,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS model_count,(SELECT COUNT(*) FROM model m JOIN model_version v ON v.id=m.current_version_id WHERE m.deleted_at IS NULL AND v.is_enabled=TRUE) AS enabled_model_count,(SELECT COUNT(*) FROM provider_credential WHERE deleted_at IS NULL) AS provider_credential_count,(SELECT COUNT(*) FROM provider_credential WHERE deleted_at IS NULL AND is_enabled=TRUE) AS enabled_provider_credential_count,(SELECT COUNT(*) FROM api_key WHERE deleted_at IS NULL) AS api_key_count,(SELECT COUNT(*) FROM api_key k JOIN api_key_version v ON v.id=k.current_version_id WHERE k.deleted_at IS NULL AND v.is_enabled=TRUE) AS enabled_api_key_count"), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(SystemOverviewV2 { provider_count: row.provider_count, enabled_provider_count: row.enabled_provider_count, model_count: row.model_count, enabled_model_count: row.enabled_model_count, provider_credential_count: row.provider_credential_count, enabled_provider_credential_count: row.enabled_provider_credential_count, api_key_count: row.api_key_count, enabled_api_key_count: row.enabled_api_key_count })
            })
        })).await
    }

    pub async fn provider_runtime(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<ProviderRuntimeV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<ProviderRuntimeRow>(diesel::sql_query("SELECT c.provider_id,COUNT(DISTINCT r.record_id) AS request_count,COUNT(DISTINCT CASE WHEN r.status='SUCCESS' THEN r.record_id END) AS success_count,COUNT(DISTINCT CASE WHEN r.status='ERROR' THEN r.record_id END) AS error_count,COUNT(DISTINCT CASE WHEN r.status='CANCELLED' THEN r.record_id END) AS cancelled_count,MAX(r.received_at) AS last_request_at,MAX(CASE WHEN r.status='ERROR' THEN r.received_at END) AS last_error_at FROM request_record r JOIN request_execution_component c ON c.request_record_id=r.record_id AND c.component_role='PRIMARY' WHERE r.received_at >= $1 AND r.received_at < $2 GROUP BY c.provider_id ORDER BY c.provider_id").bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| ProviderRuntimeV2 { provider_id: row.provider_id, request_count: row.request_count, success_count: row.success_count, error_count: row.error_count, cancelled_count: row.cancelled_count, last_request_at: row.last_request_at, last_error_at: row.last_error_at }).collect())
            })
        })).await
    }

    pub async fn usage_metrics(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<UsageMetricV2>, PersistenceError> {
        if from_ms < 0 || from_ms >= to_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid usage metric range".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<UsageMetricRow>(diesel::sql_query("SELECT q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.observation_scope AS accounting_scope,CAST(COALESCE(SUM(CASE WHEN q.availability='KNOWN' THEN q.quantity ELSE 0 END),0) AS BIGINT) AS known_quantity_sum,COALESCE(SUM(CASE WHEN q.availability='KNOWN' THEN 1 ELSE 0 END),0) AS known_count,COALESCE(SUM(CASE WHEN q.availability='UNKNOWN' THEN 1 ELSE 0 END),0) AS unknown_count,COUNT(DISTINCT CASE WHEN u.completeness='PARTIAL' THEN r.record_id END) AS partial_fact_count,COUNT(DISTINCT CASE WHEN u.finality='NON_FINAL' THEN r.record_id END) AS non_final_fact_count FROM request_record r JOIN request_usage_fact u ON u.request_record_id=r.record_id JOIN request_usage_quantity q ON q.request_record_id=r.record_id WHERE r.received_at >= $1 AND r.received_at < $2 GROUP BY q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.observation_scope ORDER BY q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.observation_scope").bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| UsageMetricV2 { measure: row.measure, direction: row.direction, modality: row.modality, cache_kind: row.cache_kind, purpose: row.purpose, accounting_scope: row.accounting_scope, known_quantity_sum: row.known_quantity_sum, known_count: row.known_count, unknown_count: row.unknown_count, partial_fact_count: row.partial_fact_count, non_final_fact_count: row.non_final_fact_count }).collect())
            })
        })).await
    }

    pub async fn dashboard_period_request_minutes(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodRequestMinuteV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<DashboardPeriodRequestMinuteRow>(
                    diesel::sql_query(r#"
                        SELECT CAST((r.received_at / 60000) AS BIGINT) * 60000 AS bucket_start_ms,
                               COUNT(*) AS request_count,
                               SUM(CASE WHEN r.status='SUCCESS' THEN 1 ELSE 0 END) AS success_count,
                               SUM(CASE WHEN r.status='ERROR' THEN 1 ELSE 0 END) AS error_count,
                               SUM(CASE WHEN r.status='CANCELLED' THEN 1 ELSE 0 END) AS cancelled_count
                          FROM request_record r
                         WHERE r.received_at >= $1 AND r.received_at < $2
                           AND ($3 IS NULL OR EXISTS (
                               SELECT 1 FROM request_execution_component e
                                WHERE e.request_record_id=r.record_id AND e.provider_id=$3
                           ))
                           AND ($4 IS NULL OR r.api_key_id=$4)
                      GROUP BY CAST((r.received_at / 60000) AS BIGINT) * 60000
                      ORDER BY bucket_start_ms
                    "#)
                    .bind::<BigInt, _>(from_ms)
                    .bind::<BigInt, _>(to_ms)
                    .bind::<Nullable<BigInt>, _>(provider_id)
                    .bind::<Nullable<BigInt>, _>(api_key_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| DashboardPeriodRequestMinuteV2 {
                    bucket_start_ms: row.bucket_start_ms,
                    request_count: row.request_count,
                    success_count: row.success_count,
                    error_count: row.error_count,
                    cancelled_count: row.cancelled_count,
                }).collect())
            })
        })).await
    }

    pub async fn dashboard_period_usage_minutes(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodUsageMinuteV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<DashboardPeriodUsageMinuteRow>(
                    diesel::sql_query(r#"
                        SELECT CAST((r.received_at / 60000) AS BIGINT) * 60000 AS bucket_start_ms,
                               q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.accounting_role,
                               CAST(COALESCE(SUM(CASE WHEN q.availability='KNOWN' THEN q.quantity ELSE 0 END),0) AS BIGINT) AS known_quantity_sum,
                               SUM(CASE WHEN q.availability='KNOWN' THEN 1 ELSE 0 END) AS known_count,
                               SUM(CASE WHEN q.availability='UNKNOWN' THEN 1 ELSE 0 END) AS unknown_count
                          FROM request_record r
                          JOIN request_usage_quantity q ON q.request_record_id=r.record_id
                          JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal
                         WHERE r.received_at >= $1 AND r.received_at < $2
                           AND ($3 IS NULL OR e.provider_id=$3)
                           AND ($4 IS NULL OR r.api_key_id=$4)
                      GROUP BY CAST((r.received_at / 60000) AS BIGINT) * 60000,
                               q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.accounting_role
                      ORDER BY bucket_start_ms,q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.accounting_role
                    "#)
                    .bind::<BigInt, _>(from_ms)
                    .bind::<BigInt, _>(to_ms)
                    .bind::<Nullable<BigInt>, _>(provider_id)
                    .bind::<Nullable<BigInt>, _>(api_key_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| DashboardPeriodUsageMinuteV2 {
                    bucket_start_ms: row.bucket_start_ms,
                    measure: row.measure,
                    direction: row.direction,
                    modality: row.modality,
                    cache_kind: row.cache_kind,
                    purpose: row.purpose,
                    accounting_role: row.accounting_role,
                    known_quantity_sum: row.known_quantity_sum,
                    known_count: row.known_count,
                    unknown_count: row.unknown_count,
                }).collect())
            })
        })).await
    }

    pub async fn dashboard_period_cost_minutes(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodCostMinuteV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<DashboardPeriodCostMinuteRow>(
                    diesel::sql_query(r#"
                        SELECT CAST((r.received_at / 60000) AS BIGINT) * 60000 AS bucket_start_ms,
                               c.currency_code,
                               CAST(SUM(c.adjusted_subtotal_picos) AS BIGINT) AS amount_picos,
                               COUNT(DISTINCT r.record_id) AS request_count
                          FROM request_record r
                          JOIN cost_component c ON c.request_record_id=r.record_id
                          JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal
                         WHERE r.received_at >= $1 AND r.received_at < $2
                           AND c.adjusted_subtotal_picos IS NOT NULL AND c.currency_code IS NOT NULL
                           AND ($3 IS NULL OR e.provider_id=$3)
                           AND ($4 IS NULL OR r.api_key_id=$4)
                      GROUP BY CAST((r.received_at / 60000) AS BIGINT) * 60000,c.currency_code
                      ORDER BY bucket_start_ms,c.currency_code
                    "#)
                    .bind::<BigInt, _>(from_ms)
                    .bind::<BigInt, _>(to_ms)
                    .bind::<Nullable<BigInt>, _>(provider_id)
                    .bind::<Nullable<BigInt>, _>(api_key_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| DashboardPeriodCostMinuteV2 {
                    bucket_start_ms: row.bucket_start_ms,
                    currency_code: row.currency_code,
                    amount_picos: row.amount_picos,
                    request_count: row.request_count,
                }).collect())
            })
        })).await
    }

    pub async fn dashboard_period_usage_facts(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<DashboardPeriodUsageFactsV2, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let row = diesel_async::RunQueryDsl::get_result::<DashboardPeriodUsageFactsRow>(
                    diesel::sql_query(r#"
                        SELECT COUNT(*) AS fact_count,
                               COALESCE(SUM(CASE WHEN u.completeness='COMPLETE' THEN 1 ELSE 0 END),0) AS complete_count,
                               COALESCE(SUM(CASE WHEN u.completeness='PARTIAL' THEN 1 ELSE 0 END),0) AS partial_count,
                               COALESCE(SUM(CASE WHEN u.finality='NON_FINAL' THEN 1 ELSE 0 END),0) AS non_final_count,
                               CAST(COALESCE(SUM(u.request_count),0) AS BIGINT) AS request_count_sum,
                               COALESCE(SUM(CASE WHEN u.request_count IS NOT NULL THEN 1 ELSE 0 END),0) AS request_count_known
                          FROM request_record r
                          JOIN request_usage_fact u ON u.request_record_id=r.record_id
                         WHERE r.received_at >= $1 AND r.received_at < $2
                           AND ($3 IS NULL OR EXISTS (
                               SELECT 1 FROM request_execution_component e
                                WHERE e.request_record_id=r.record_id AND e.provider_id=$3
                           ))
                           AND ($4 IS NULL OR r.api_key_id=$4)
                    "#)
                    .bind::<BigInt, _>(from_ms)
                    .bind::<BigInt, _>(to_ms)
                    .bind::<Nullable<BigInt>, _>(provider_id)
                    .bind::<Nullable<BigInt>, _>(api_key_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                Ok(DashboardPeriodUsageFactsV2 {
                    fact_count: row.fact_count,
                    complete_count: row.complete_count,
                    partial_count: row.partial_count,
                    non_final_count: row.non_final_count,
                    request_count_sum: row.request_count_sum,
                    request_count_known: row.request_count_known,
                })
            })
        })).await
    }

    pub async fn dashboard_period_top_requests(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodTopCountV2>, PersistenceError> {
        load_dashboard_period_top_counts(
            database,
            r#"
                SELECT e.provider_id,p.current_name AS provider_name,e.model_id,m.current_public_name AS model_name,
                       COUNT(DISTINCT r.record_id) AS value,COUNT(DISTINCT r.record_id) AS request_count
                  FROM request_record r
                  JOIN request_execution_component e ON e.request_record_id=r.record_id
                  JOIN provider p ON p.id=e.provider_id
                  JOIN model m ON m.id=e.model_id
                 WHERE r.received_at >= $1 AND r.received_at < $2
                   AND ($3 IS NULL OR e.provider_id=$3)
                   AND ($4 IS NULL OR r.api_key_id=$4)
              GROUP BY e.provider_id,p.current_name,e.model_id,m.current_public_name
            "#,
            from_ms,
            to_ms,
            provider_id,
            api_key_id,
        ).await
    }

    pub async fn dashboard_period_top_tokens(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodTopCountV2>, PersistenceError> {
        load_dashboard_period_top_counts(
            database,
            r#"
                SELECT e.provider_id,p.current_name AS provider_name,e.model_id,m.current_public_name AS model_name,
                       CAST(COALESCE(SUM(q.quantity),0) AS BIGINT) AS value,COUNT(DISTINCT r.record_id) AS request_count
                  FROM request_record r
                  JOIN request_usage_quantity q ON q.request_record_id=r.record_id
                  JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal
                  JOIN provider p ON p.id=e.provider_id
                  JOIN model m ON m.id=e.model_id
                 WHERE r.received_at >= $1 AND r.received_at < $2
                   AND q.measure='TOKEN' AND q.availability='KNOWN'
                   AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF')
                   AND ($3 IS NULL OR e.provider_id=$3)
                   AND ($4 IS NULL OR r.api_key_id=$4)
              GROUP BY e.provider_id,p.current_name,e.model_id,m.current_public_name
            "#,
            from_ms,
            to_ms,
            provider_id,
            api_key_id,
        ).await
    }

    pub async fn dashboard_period_top_costs(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        provider_id: Option<i64>,
        api_key_id: Option<i64>,
    ) -> Result<Vec<DashboardPeriodTopCostV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<DashboardPeriodTopCostRow>(
                    diesel::sql_query(r#"
                        SELECT e.provider_id,p.current_name AS provider_name,e.model_id,m.current_public_name AS model_name,
                               c.currency_code,CAST(SUM(c.adjusted_subtotal_picos) AS BIGINT) AS amount_picos,
                               COUNT(DISTINCT r.record_id) AS request_count,
                               CAST(SUM(usd.usd_amount_picos) AS BIGINT) AS usd_amount_picos
                          FROM request_record r
                          JOIN cost_component c ON c.request_record_id=r.record_id
                          JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal
                          JOIN provider p ON p.id=e.provider_id
                          JOIN model m ON m.id=e.model_id
                     LEFT JOIN cost_usd_component usd ON usd.request_record_id=c.request_record_id AND usd.component_ordinal=c.component_ordinal AND usd.amount_kind='VALUATION'
                         WHERE r.received_at >= $1 AND r.received_at < $2
                           AND c.adjusted_subtotal_picos IS NOT NULL AND c.currency_code IS NOT NULL
                           AND ($3 IS NULL OR e.provider_id=$3)
                           AND ($4 IS NULL OR r.api_key_id=$4)
                      GROUP BY e.provider_id,p.current_name,e.model_id,m.current_public_name,c.currency_code
                    "#)
                    .bind::<BigInt, _>(from_ms)
                    .bind::<BigInt, _>(to_ms)
                    .bind::<Nullable<BigInt>, _>(provider_id)
                    .bind::<Nullable<BigInt>, _>(api_key_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| DashboardPeriodTopCostV2 {
                    provider_id: row.provider_id,
                    provider_name: row.provider_name,
                    model_id: row.model_id,
                    model_name: row.model_name,
                    currency_code: row.currency_code,
                    amount_picos: row.amount_picos,
                    request_count: row.request_count,
                    usd_amount_picos: row.usd_amount_picos,
                }).collect())
            })
        })).await
    }

    pub async fn count_metric_ingested(
        database: &DatabaseRuntime,
    ) -> Result<i64, PersistenceError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<CountRow>(
                            diesel::sql_query(
                                "SELECT COUNT(*) AS count FROM metric_ingested_request_record",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map(|row| row.count)
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn pending_metric_request_ids(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        limit: i64,
    ) -> Result<Vec<i64>, PersistenceError> {
        if !(1..=5_000).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid metric scan limit".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<IdRow>(diesel::sql_query("SELECT r.record_id AS id FROM request_record r LEFT JOIN metric_ingested_request_record m ON m.request_record_id=r.record_id WHERE m.request_record_id IS NULL AND r.received_at >= $1 AND r.received_at < $2 ORDER BY r.received_at,r.record_id LIMIT $3").bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms).bind::<BigInt,_>(limit), &mut **conn).await.map(|rows| rows.into_iter().map(|row| row.id).collect()).map_err(PersistenceError::from)
            })
        })).await
    }
    pub async fn load_api_key_quota_baseline(
        database: &DatabaseRuntime,
        api_key_id: i64,
        timestamp_ms: i64,
    ) -> Result<ApiKeyRollupBaseline, PersistenceError> {
        let expected = ApiKeyRollupBaseline::for_timestamp(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let rows = load_quota_rows(
            database,
            Some(api_key_id),
            expected.day_bucket,
            expected.month_bucket,
            timestamp_ms,
        )
        .await?;
        ApiKeyRollupBaseline::from_rollups(api_key_id, timestamp_ms, &rows)
            .map_err(|error| PersistenceError::InternalServerError(Some(error.to_string())))
    }

    pub async fn list_current_api_key_quota_rollups(
        database: &DatabaseRuntime,
        timestamp_ms: i64,
    ) -> Result<Vec<ApiKeyQuotaRollup>, PersistenceError> {
        let expected = ApiKeyRollupBaseline::for_timestamp(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        load_quota_rows(
            database,
            None,
            expected.day_bucket,
            expected.month_bucket,
            timestamp_ms,
        )
        .await
    }

    pub async fn list_requests(
        database: &DatabaseRuntime,
        boundary: RequestReadBoundaryV2,
        limit: i64,
    ) -> Result<RequestPageV2, PersistenceError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "request page size must be between 1 and 100".to_string(),
            )));
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let after_received = boundary.after.map(|value| value.received_at);
                        let after_id = boundary.after.map(|value| value.record_id);
                        let rows = diesel_async::RunQueryDsl::load::<RequestSummaryRow>(
                            diesel::sql_query(r#"
                                WITH component_cost AS (
                                    SELECT request_record_id, COUNT(*) AS component_count,
                                           SUM(CASE WHEN adjusted_subtotal_picos IS NULL THEN 1 ELSE 0 END) AS unknown_component_count,
                                           SUM(CASE WHEN billing_mode <> 'FREE' THEN 1 ELSE 0 END) AS valuation_applicable_count,
                                           COUNT(DISTINCT currency_code) AS currency_count,
                                           MIN(currency_code) AS single_currency,
                                           CAST(SUM(adjusted_subtotal_picos) AS BIGINT) AS known_amount
                                      FROM cost_component
                                  GROUP BY request_record_id
                                ), usage_summary AS (
                                    SELECT request_record_id,
                                           CAST(SUM(CASE WHEN measure='TOKEN' AND direction='INPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_input_tokens,
                                           CAST(SUM(CASE WHEN measure='TOKEN' AND direction='INPUT' AND cache_kind='READ' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_cache_read_input_tokens,
                                           CAST(SUM(CASE WHEN measure='TOKEN' AND direction='OUTPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_output_tokens,
                                           CAST(SUM(CASE WHEN measure='IMAGE' AND direction='INPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_input_images,
                                           CAST(SUM(CASE WHEN measure='IMAGE' AND direction='OUTPUT' AND availability='KNOWN' AND accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN quantity END) AS BIGINT) AS known_output_images,
                                           SUM(CASE WHEN availability='UNKNOWN' THEN 1 ELSE 0 END) AS unknown_usage_count
                                      FROM request_usage_quantity
                                  GROUP BY request_record_id
                                )
                                SELECT CAST(0 AS BIGINT) AS total_count, r.record_id, r.request_id, r.api_key_id, kv.name AS api_key_name, r.operation, r.status,
                                       r.terminal_stage, r.visibility, r.error_code,
                                       r.requested_model_name, r.received_at,
                                       lm.current_public_name AS logical_model_name, ec.public_name AS physical_model_name, ec.upstream_model_name AS upstream_model_name,
                                       r.total_duration_ms, r.first_response_body_after_ms, r.first_token_after_ms,
                                       CAST(1 AS BIGINT) AS request_count,
                                       u.completeness AS usage_completeness, u.finality AS usage_finality,
                                       us.known_input_tokens, us.known_cache_read_input_tokens, us.known_output_tokens,
                                       us.known_input_images, us.known_output_images,
                                       CASE WHEN u.request_record_id IS NULL THEN NULL ELSE u.known_token_lower_bound END AS known_token_lower_bound,
                                       COALESCE(us.unknown_usage_count, 0) AS unknown_usage_count,
                                       s.status AS settlement_status, f.status AS rating_status,
                                       COALESCE(cc.component_count, 0) AS component_count,
                                       COALESCE(cc.unknown_component_count, 0) AS unknown_component_count,
                                       CASE WHEN cc.currency_count=1 THEN cc.single_currency END AS single_source_currency,
                                       CASE WHEN cc.currency_count=1 AND cc.unknown_component_count=0 THEN cc.known_amount END AS known_source_amount_picos,
                                       CASE WHEN cc.valuation_applicable_count>0 THEN usd.usd_amount_picos END AS usd_amount_picos,
                                       dc.source AS diagnostic_source,dc.entry_kind AS diagnostic_entry_kind,dc.case_id AS diagnostic_case_id,
                                       dc.template_version AS diagnostic_template_version,dc.step_ordinal AS diagnostic_step_ordinal,
                                       dc.channel_type AS diagnostic_channel_type,dc.api_id AS diagnostic_api_id
                                  FROM request_record r
                                  JOIN api_key_version kv ON kv.id=r.api_key_version_id AND kv.api_key_id=r.api_key_id
                             LEFT JOIN logical_model lm ON lm.id=r.logical_model_id
                             LEFT JOIN request_execution_component ec ON ec.request_record_id=r.record_id AND ec.component_role='PRIMARY'
                             LEFT JOIN request_usage_fact u ON u.request_record_id=r.record_id
                             LEFT JOIN usage_summary us ON us.request_record_id=r.record_id
                             LEFT JOIN cost_fact f ON f.request_record_id=r.record_id
                             LEFT JOIN component_cost cc ON cc.request_record_id=r.record_id
                             LEFT JOIN credit_settlement s ON s.request_record_id=r.record_id
                             LEFT JOIN cost_usd_fact usd ON usd.request_record_id=r.record_id AND usd.amount_kind='VALUATION'
                             LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id
                                 WHERE (r.received_at<$1 OR (r.received_at=$1 AND r.record_id<=$2))
                                   AND ($3 IS NULL OR r.received_at<$3 OR (r.received_at=$3 AND r.record_id<$4))
                              ORDER BY r.received_at DESC, r.record_id DESC
                                 LIMIT $5
                            "#)
                            .bind::<BigInt, _>(boundary.cutoff.received_at)
                            .bind::<BigInt, _>(boundary.cutoff.record_id)
                            .bind::<Nullable<BigInt>, _>(after_received)
                            .bind::<Nullable<BigInt>, _>(after_id)
                            .bind::<BigInt, _>(limit),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let items = rows.into_iter().map(map_request_summary).collect::<Vec<_>>();
                        let next = (items.len() == usize::try_from(limit).unwrap_or_default())
                            .then(|| items.last())
                            .flatten()
                            .map(|item| RequestCursorV2 { received_at: item.received_at, record_id: item.record_id });
                        Ok(RequestPageV2 { items, next })
                    })
                })
            })
            .await
    }

    pub async fn list_requests_numbered(
        database: &DatabaseRuntime,
        filters: RequestListFiltersV2,
        snapshot_at: i64,
        page: i64,
        page_size: i64,
    ) -> Result<RequestNumberedPageV2, PersistenceError> {
        if page <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "request page must be positive".into(),
            )));
        }
        if !(1..=MAX_PAGE_SIZE).contains(&page_size) {
            return Err(PersistenceError::ParamInvalid(Some(
                "request page size must be between 1 and 100".into(),
            )));
        }
        if snapshot_at < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "request snapshot must be non-negative".into(),
            )));
        }
        for (value, name) in [
            (filters.api_key_id, "api_key_id"),
            (filters.user_id, "user_id"),
            (filters.provider_id, "provider_id"),
            (filters.model_id, "model_id"),
            (filters.provider_credential_id, "provider_credential_id"),
            (filters.logical_model_id, "logical_model_id"),
        ] {
            if value.is_some_and(|value| value <= 0) {
                return Err(PersistenceError::ParamInvalid(Some(format!(
                    "{name} must be positive"
                ))));
            }
        }
        for (minimum, maximum, name) in [
            (
                filters.received_at_from,
                filters.received_at_to,
                "received_at",
            ),
            (
                filters.total_duration_ms_min,
                filters.total_duration_ms_max,
                "total_duration_ms",
            ),
            (
                filters.known_token_lower_bound_min,
                filters.known_token_lower_bound_max,
                "known_token_lower_bound",
            ),
        ] {
            if minimum.is_some_and(|value| value < 0) || maximum.is_some_and(|value| value < 0) {
                return Err(PersistenceError::ParamInvalid(Some(format!(
                    "{name} range must be non-negative"
                ))));
            }
            if minimum
                .zip(maximum)
                .is_some_and(|(minimum, maximum)| minimum > maximum)
            {
                return Err(PersistenceError::ParamInvalid(Some(format!(
                    "{name} minimum must not exceed maximum"
                ))));
            }
        }
        if filters.transform_failure_origin.is_some()
            && filters.transform_failure_origin_is_null.is_some()
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "transform failure origin filters conflict".into(),
            )));
        }
        if filters
            .request_source
            .as_deref()
            .is_some_and(|source| !matches!(source, "STANDARD" | "ADMIN_DIAGNOSTIC"))
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "request_source must be STANDARD or ADMIN_DIAGNOSTIC".into(),
            )));
        }
        let offset = page
            .checked_sub(1)
            .and_then(|value| value.checked_mul(page_size))
            .ok_or_else(|| {
                PersistenceError::ParamInvalid(Some("request page is too large".into()))
            })?;

        let operations = filters
            .operations
            .map(crate::statistics::OperationsRecordScope::new)
            .transpose()?;

        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        let user_filter = filters.user_id.map(|id| format!(" AND r.user_id={id}")).unwrap_or_default();
                        let joins = operations.as_ref().map_or("", |scope| scope.joins);
                        let operations_filter = operations.as_ref().map_or_else(String::new, |scope| format!(" AND ({})", scope.predicate));
                        let query = format!(r#"
                                WITH filtered AS (
                                    SELECT r.record_id,COUNT(*) OVER() AS total_count
                                      FROM request_record r
                                       {joins}
                                     WHERE ($1 IS NULL OR r.request_id=$1)
                                       AND ($2 IS NULL OR r.client_request_id=$2)
                                       AND ($3 IS NULL OR r.api_key_id=$3)
                                       {user_filter}
                                       AND ($4 IS NULL OR EXISTS (
                                           SELECT 1 FROM request_execution_component e
                                            WHERE e.request_record_id=r.record_id
                                              AND e.component_role='PRIMARY' AND e.provider_id=$4
                                       ))
                                       AND ($5 IS NULL OR EXISTS (
                                           SELECT 1 FROM request_execution_component e
                                            WHERE e.request_record_id=r.record_id
                                              AND e.component_role='PRIMARY' AND e.model_id=$5
                                       ))
                                       AND (($6 IS NULL AND $7 IS NULL AND $8 IS NULL) OR EXISTS (
                                           SELECT 1 FROM request_channel_api_snapshot c
                                            WHERE c.request_record_id=r.record_id
                                              AND ($6 IS NULL OR c.channel_type=$6)
                                              AND ($7 IS NULL OR c.api_id=$7)
                                              AND ($8 IS NULL OR c.provider_credential_id=$8)
                                       ))
                                       AND ($9 IS NULL OR r.logical_model_id=$9)
                                       AND ($10 IS NULL OR r.requested_model_namespace=$10)
                                       AND ($11 IS NULL OR r.requested_model_variant=$11)
                                       AND ($12 IS NULL OR r.operation=$12)
                                       AND ($13 IS NULL OR r.status=$13)
                                       AND ($14 IS NULL OR r.downstream_protocol=$14)
                                       AND ($15 IS NULL OR r.visibility=$15)
                                       AND ($16 IS NULL OR r.error_code=$16)
                                       AND ($17 IS NULL OR r.received_at >= $17)
                                       AND ($18 IS NULL OR r.received_at < $18)
                                       AND ($19 IS NULL OR r.total_duration_ms >= $19)
                                       AND ($20 IS NULL OR r.total_duration_ms <= $20)
                                       AND ($21 IS NULL OR EXISTS (
                                           SELECT 1 FROM request_usage_fact u
                                            WHERE u.request_record_id=r.record_id
                                              AND u.known_token_lower_bound >= $21
                                       ))
                                       AND ($22 IS NULL OR EXISTS (
                                           SELECT 1 FROM request_usage_fact u
                                            WHERE u.request_record_id=r.record_id
                                              AND u.known_token_lower_bound <= $22
                                       ))
                                       AND ($23 IS NULL OR (
                                           SELECT MAX(CASE t.highest_outcome
                                               WHEN 'EXACT' THEN 0 WHEN 'LOSSY' THEN 1 WHEN 'FAILED' THEN 2
                                               ELSE NULL END)
                                             FROM request_transform_segment_projection t
                                            WHERE t.request_record_id=r.record_id
                                              AND ($24 IS NULL OR t.segment=$24)
                                       ) = CASE $23
                                           WHEN 'EXACT' THEN 0 WHEN 'LOSSY' THEN 1 WHEN 'FAILED' THEN 2
                                           ELSE NULL END)
                                       AND ($24 IS NULL OR EXISTS (
                                           SELECT 1 FROM request_transform_segment_projection t
                                            WHERE t.request_record_id=r.record_id AND t.segment=$24
                                       ))
                                       AND (($25 IS NULL AND $26 IS NULL AND $27 IS NULL AND $28 IS NULL AND $29 IS NULL) OR EXISTS (
                                           SELECT 1 FROM request_transform_issue_projection i
                                            WHERE i.request_record_id=r.record_id
                                              AND ($24 IS NULL OR i.segment=$24)
                                              AND ($25 IS NULL OR i.outcome=$25)
                                              AND ($26 IS NULL OR i.action=$26)
                                              AND ($27 IS NULL OR i.reason_code=$27)
                                              AND ($28 IS NULL OR i.failure_origin=$28)
                                              AND ($29 IS NULL
                                                   OR ($29=TRUE AND i.failure_origin IS NULL)
                                                   OR ($29=FALSE AND i.failure_origin IS NOT NULL))
                                       ))
                                       AND ($30 IS NULL
                                            OR ($30='ADMIN_DIAGNOSTIC' AND EXISTS (SELECT 1 FROM request_diagnostic_context d WHERE d.request_record_id=r.record_id))
                                            OR ($30='STANDARD' AND NOT EXISTS (SELECT 1 FROM request_diagnostic_context d WHERE d.request_record_id=r.record_id)))
                                       AND r.persisted_at <= $31
                                       {operations_filter}
                                  ORDER BY r.received_at DESC,r.record_id DESC
                                     LIMIT $32 OFFSET $33
                                ), component_cost AS (
                                    SELECT c.request_record_id,COUNT(*) AS component_count,
                                           SUM(CASE WHEN c.adjusted_subtotal_picos IS NULL THEN 1 ELSE 0 END) AS unknown_component_count,
                                           SUM(CASE WHEN c.billing_mode <> 'FREE' THEN 1 ELSE 0 END) AS valuation_applicable_count,
                                           COUNT(DISTINCT c.currency_code) AS currency_count,
                                           MIN(c.currency_code) AS single_currency,
                                           CAST(SUM(c.adjusted_subtotal_picos) AS BIGINT) AS known_amount
                                      FROM cost_component c JOIN filtered x ON x.record_id=c.request_record_id
                                  GROUP BY c.request_record_id
                                ), usage_summary AS (
                                    SELECT q.request_record_id,
                                           CAST(SUM(CASE WHEN q.measure='TOKEN' AND q.direction='INPUT' AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN q.quantity END) AS BIGINT) AS known_input_tokens,
                                           CAST(SUM(CASE WHEN q.measure='TOKEN' AND q.direction='INPUT' AND q.cache_kind='READ' AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN q.quantity END) AS BIGINT) AS known_cache_read_input_tokens,
                                           CAST(SUM(CASE WHEN q.measure='TOKEN' AND q.direction='OUTPUT' AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN q.quantity END) AS BIGINT) AS known_output_tokens,
                                           CAST(SUM(CASE WHEN q.measure='IMAGE' AND q.direction='INPUT' AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN q.quantity END) AS BIGINT) AS known_input_images,
                                           CAST(SUM(CASE WHEN q.measure='IMAGE' AND q.direction='OUTPUT' AND q.availability='KNOWN' AND q.accounting_role IN ('CHARGEABLE','BILLABLE_LEAF') THEN q.quantity END) AS BIGINT) AS known_output_images,
                                           SUM(CASE WHEN q.availability='UNKNOWN' THEN 1 ELSE 0 END) AS unknown_usage_count
                                      FROM request_usage_quantity q JOIN filtered x ON x.record_id=q.request_record_id
                                  GROUP BY q.request_record_id
                                )
                                SELECT x.total_count,r.record_id,r.request_id,r.api_key_id,kv.name AS api_key_name,
                                       r.operation,r.status,r.terminal_stage,r.visibility,r.error_code,
                                       r.requested_model_name,r.received_at,r.total_duration_ms,
                                       lm.current_public_name AS logical_model_name,ec.public_name AS physical_model_name,ec.upstream_model_name AS upstream_model_name,
                                       r.first_response_body_after_ms,r.first_token_after_ms,
                                       CAST(1 AS BIGINT) AS request_count,
                                       u.completeness AS usage_completeness,u.finality AS usage_finality,
                                       us.known_input_tokens,us.known_cache_read_input_tokens,us.known_output_tokens,
                                       us.known_input_images,us.known_output_images,
                                       CASE WHEN u.request_record_id IS NULL THEN NULL ELSE u.known_token_lower_bound END AS known_token_lower_bound,
                                       COALESCE(us.unknown_usage_count,0) AS unknown_usage_count,
                                       s.status AS settlement_status,cf.status AS rating_status,
                                       COALESCE(cc.component_count,0) AS component_count,
                                       COALESCE(cc.unknown_component_count,0) AS unknown_component_count,
                                       CASE WHEN cc.currency_count=1 THEN cc.single_currency END AS single_source_currency,
                                       CASE WHEN cc.currency_count=1 AND cc.unknown_component_count=0 THEN cc.known_amount END AS known_source_amount_picos,
                                       CASE WHEN cc.valuation_applicable_count>0 THEN usd.usd_amount_picos END AS usd_amount_picos,
                                       dc.source AS diagnostic_source,dc.entry_kind AS diagnostic_entry_kind,dc.case_id AS diagnostic_case_id,
                                       dc.template_version AS diagnostic_template_version,dc.step_ordinal AS diagnostic_step_ordinal,
                                       dc.channel_type AS diagnostic_channel_type,dc.api_id AS diagnostic_api_id
                                  FROM filtered x JOIN request_record r ON r.record_id=x.record_id
                                  JOIN api_key_version kv ON kv.id=r.api_key_version_id AND kv.api_key_id=r.api_key_id
                             LEFT JOIN logical_model lm ON lm.id=r.logical_model_id
                             LEFT JOIN request_execution_component ec ON ec.request_record_id=r.record_id AND ec.component_role='PRIMARY'
                             LEFT JOIN request_usage_fact u ON u.request_record_id=r.record_id
                             LEFT JOIN usage_summary us ON us.request_record_id=r.record_id
                             LEFT JOIN cost_fact cf ON cf.request_record_id=r.record_id
                             LEFT JOIN component_cost cc ON cc.request_record_id=r.record_id
                             LEFT JOIN credit_settlement s ON s.request_record_id=r.record_id
                             LEFT JOIN cost_usd_fact usd ON usd.request_record_id=r.record_id AND usd.amount_kind='VALUATION'
                             LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id
                              ORDER BY r.received_at DESC,r.record_id DESC
                            "#);
                        let query = if postgres { query } else { crate::statistics::numbered_parameters(&query, '?', 0) };
                        let mut query = diesel::sql_query(query)
                            .bind::<Nullable<Text>, _>(filters.request_id)
                            .bind::<Nullable<Text>, _>(filters.client_request_id)
                            .bind::<Nullable<BigInt>, _>(filters.api_key_id)
                            .bind::<Nullable<BigInt>, _>(filters.provider_id)
                            .bind::<Nullable<BigInt>, _>(filters.model_id)
                            .bind::<Nullable<Text>, _>(filters.channel_type)
                            .bind::<Nullable<Text>, _>(filters.api_id)
                            .bind::<Nullable<BigInt>, _>(filters.provider_credential_id)
                            .bind::<Nullable<BigInt>, _>(filters.logical_model_id)
                            .bind::<Nullable<Text>, _>(filters.requested_model_namespace)
                            .bind::<Nullable<Text>, _>(filters.requested_model_variant)
                            .bind::<Nullable<Text>, _>(filters.operation)
                            .bind::<Nullable<Text>, _>(filters.status)
                            .bind::<Nullable<Text>, _>(filters.downstream_protocol)
                            .bind::<Nullable<Text>, _>(filters.visibility)
                            .bind::<Nullable<Text>, _>(filters.error_code)
                            .bind::<Nullable<BigInt>, _>(filters.received_at_from)
                            .bind::<Nullable<BigInt>, _>(filters.received_at_to)
                            .bind::<Nullable<BigInt>, _>(filters.total_duration_ms_min)
                            .bind::<Nullable<BigInt>, _>(filters.total_duration_ms_max)
                            .bind::<Nullable<BigInt>, _>(filters.known_token_lower_bound_min)
                            .bind::<Nullable<BigInt>, _>(filters.known_token_lower_bound_max)
                            .bind::<Nullable<Text>, _>(filters.transform_outcome)
                            .bind::<Nullable<Text>, _>(filters.transform_segment)
                            .bind::<Nullable<Text>, _>(filters.transform_issue_outcome)
                            .bind::<Nullable<Text>, _>(filters.transform_action)
                            .bind::<Nullable<Text>, _>(filters.transform_reason_code)
                            .bind::<Nullable<Text>, _>(filters.transform_failure_origin)
                            .bind::<Nullable<Bool>, _>(filters.transform_failure_origin_is_null)
                            .bind::<Nullable<Text>, _>(filters.request_source)
                            .bind::<BigInt, _>(snapshot_at)
                            .bind::<BigInt, _>(page_size)
                            .bind::<BigInt, _>(offset).into_boxed();
                        if let Some(scope) = operations {
                            for value in scope.values {
                                query = match value {
                                    crate::statistics::OperationsRecordBind::Number(v) => query.bind::<BigInt,_>(v),
                                    crate::statistics::OperationsRecordBind::Text(v) => query.bind::<Text,_>(v),
                                };
                            }
                        }
                        let rows = diesel_async::RunQueryDsl::load::<RequestSummaryRow>(query,
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let total = rows.first().map_or(0, |row| row.total_count);
                        Ok(RequestNumberedPageV2 {
                            items: rows.into_iter().map(map_request_summary).collect(),
                            page,
                            page_size,
                            total,
                            snapshot_at,
                        })
                    })
                })
            })
            .await
    }

    pub async fn load_cost_components(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestCostComponentV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<CostComponentRow>(
                    diesel::sql_query(
                        "SELECT c.component_ordinal,e.component_role,e.provider_id,e.model_id,c.status AS rating_status,c.currency_code AS source_currency_code,c.adjusted_subtotal_picos AS source_amount_picos,c.billing_mode,u.usd_amount_picos,c.rate_card_id,c.rate_card_version_id,rv.pricing_schema_version AS rate_card_schema_version,c.price_profile,s.schedule_id,s.schedule_version_id,s.schedule_sha256,s.matched AS schedule_matched FROM cost_component c JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' LEFT JOIN rate_card_version rv ON rv.id=c.rate_card_version_id LEFT JOIN cost_component_schedule_ref s ON s.request_record_id=c.request_record_id AND s.component_ordinal=c.component_ordinal WHERE c.request_record_id=$1 ORDER BY c.component_ordinal"
                    ).bind::<BigInt,_>(request_record_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                rows.into_iter().map(|row| {
                    let policy = RetainedAccountingPolicy::from_storage(&row.billing_mode)
                        .map_err(|_| PersistenceError::InternalServerError(Some("invalid retained component accounting policy".into())))?;
                    let valuation_amount_picos = (!policy.legacy_valuation_is_unrated())
                        .then_some(row.source_amount_picos)
                        .flatten()
                        .map(|amount| amount.to_string());
                    let schedule = match (row.schedule_id, row.schedule_version_id, row.schedule_sha256, row.schedule_matched) {
                        (None, None, None, None) => None,
                        (Some(schedule_id), Some(version_id), Some(digest), Some(matched)) => {
                            let digest = ContentDigest::try_from_slice(&digest).map_err(|error| {
                                PersistenceError::InternalServerError(Some(format!("invalid cost component schedule digest: {error}")))
                            })?;
                            Some(RequestCostScheduleRefV1 { schedule_id, version_id, digest: digest.to_hex(), matched })
                        }
                        _ => return Err(PersistenceError::InternalServerError(Some("incomplete cost component schedule reference".into()))),
                    };
                    Ok(RequestCostComponentV2 {
                        component_ordinal: row.component_ordinal,
                        component_role: row.component_role,
                        provider_id: row.provider_id,
                        model_id: row.model_id,
                        rating_status: row.rating_status,
                        source_currency_code: row.source_currency_code,
                        source_amount_picos: row.source_amount_picos,
                        valuation_amount_picos,
                        valuation_applicable: !policy.legacy_valuation_is_unrated(),
                        usd_amount_picos: row.usd_amount_picos,
                        wallet_debit_enabled: policy.requires_wallet(),
                        cost_attribution: policy.cost_attribution(),
                        rate_card_id: row.rate_card_id,
                        rate_card_version_id: row.rate_card_version_id,
                        rate_card_schema_version: row.rate_card_schema_version,
                        price_profile: row.price_profile,
                        schedule,
                    })
                }).collect()
            })
        })).await
    }

    /// The priced selector lines of a request, in component and line order.
    pub async fn load_cost_lines(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestCostLineV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<CostLineRow>(diesel::sql_query("SELECT component_ordinal,line_ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,observation_scope,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source,image_result_id FROM cost_line WHERE request_record_id=$1 ORDER BY component_ordinal,line_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| RequestCostLineV2 { component_ordinal: row.component_ordinal, line_ordinal: row.line_ordinal, selector_kind: row.selector_kind, measure: row.measure, direction: row.direction, modality: row.modality, cache_kind: row.cache_kind, purpose: row.purpose, observation_scope: row.observation_scope, quantity: row.quantity, pricing_quantity: row.pricing_quantity, unit_amount_picos: row.unit_amount_picos, unit_amount_picos_exact: row.unit_amount_picos.to_string(), amount_picos: row.amount_picos, amount_picos_exact: row.amount_picos.to_string(), unit_price_source: row.unit_price_source, image_result_id: row.image_result_id }).collect())
            })
        })).await
    }

    /// The typed issues a terminal rating recorded for a request. They are the
    /// operator-visible reason a component stayed unrated (for example an
    /// image price table without a trusted specification).
    pub async fn load_cost_issues(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestCostIssueV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<CostIssueRow>(diesel::sql_query("SELECT component_ordinal,issue_ordinal,code,detail FROM cost_issue WHERE request_record_id=$1 ORDER BY component_ordinal,issue_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| RequestCostIssueV2 { component_ordinal: row.component_ordinal, issue_ordinal: row.issue_ordinal, code: row.code, detail: row.detail }).collect())
            })
        })).await
    }

    pub async fn load_usage_quantities(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestUsageQuantityV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<UsageQuantityRow>(diesel::sql_query("SELECT component_ordinal,quantity_ordinal,measure,direction,modality,cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source,unknown_reason FROM request_usage_quantity WHERE request_record_id=$1 ORDER BY component_ordinal,quantity_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| RequestUsageQuantityV2 { component_ordinal: row.component_ordinal, quantity_ordinal: row.quantity_ordinal, measure: row.measure, direction: row.direction, modality: row.modality, cache_kind: row.cache_kind, purpose: row.purpose, observation_scope: row.observation_scope, accounting_role: row.accounting_role, availability: row.availability, quantity: row.quantity, source: row.source, unknown_reason: row.unknown_reason }).collect())
            })
        })).await
    }

    pub async fn load_image_results(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestImageResultV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<ImageResultRow>(diesel::sql_query("SELECT r.component_ordinal,r.result_ordinal,r.result_id,r.result_class,r.source,r.projected,s.width,s.width_source,s.height,s.height_source,s.resolution_namespace,s.resolution_value,s.resolution_source,s.quality_namespace,s.quality_value,s.quality_source FROM request_image_result r LEFT JOIN request_image_spec s ON s.request_record_id=r.request_record_id AND s.component_ordinal=r.component_ordinal AND s.result_ordinal=r.result_ordinal WHERE r.request_record_id=$1 ORDER BY r.component_ordinal,r.result_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| RequestImageResultV2 { component_ordinal: row.component_ordinal, result_ordinal: row.result_ordinal, result_id: row.result_id, result_class: row.result_class, source: row.source, projected: row.projected, width: row.width, width_source: row.width_source, height: row.height, height_source: row.height_source, resolution_namespace: row.resolution_namespace, resolution_value: row.resolution_value, resolution_source: row.resolution_source, quality_namespace: row.quality_namespace, quality_value: row.quality_value, quality_source: row.quality_source }).collect())
            })
        })).await
    }

    pub async fn load_credit_settlement(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<RequestCreditSettlementV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let settlement = diesel_async::RunQueryDsl::get_result::<SettlementRow>(diesel::sql_query("SELECT status,credit_account_id,account_currency_code,converted_amount_picos,unknown_exposure_added,failure_reason FROM credit_settlement WHERE request_record_id=$1").bind::<BigInt,_>(request_record_id), &mut **conn).await.optional().map_err(PersistenceError::from)?;
                let Some(settlement) = settlement else { return Ok(None); };
                let components = diesel_async::RunQueryDsl::load::<SettlementComponentRow>(diesel::sql_query("SELECT component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos,issue_code FROM credit_settlement_component WHERE request_record_id=$1 ORDER BY component_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(Some(RequestCreditSettlementV2 { status: settlement.status, credit_account_id: settlement.credit_account_id, account_currency_code: settlement.account_currency_code, converted_amount_picos: settlement.converted_amount_picos, unknown_exposure_added: settlement.unknown_exposure_added, failure_reason: settlement.failure_reason, components: components.into_iter().map(|row| RequestCreditSettlementComponentV2 { component_ordinal: row.component_ordinal, source_currency_code: row.source_currency_code, source_amount_picos: row.source_amount_picos, account_currency_code: row.account_currency_code, converted_amount_picos: row.converted_amount_picos, issue_code: row.issue_code }).collect() }))
            })
        })).await
    }

    /// Reads the actual request debit from the immutable wallet ledger. A
    /// settlement draft alone is not evidence that money was deducted.
    pub async fn load_wallet_debit(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<RequestWalletDebitV1>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let debit = diesel_async::RunQueryDsl::get_result::<WalletDebitRow>(
                    diesel::sql_query("SELECT t.amount_picos,a.currency_code AS account_currency_code FROM credit_transaction t JOIN credit_account a ON a.id=t.credit_account_id WHERE t.request_record_id=$1 AND t.kind='COST_DEBIT'")
                        .bind::<BigInt,_>(request_record_id),
                    &mut **conn,
                ).await.optional().map_err(PersistenceError::from)?;
                let Some(debit) = debit else { return Ok(None); };
                let debited_amount = debit.amount_picos.checked_neg()
                    .filter(|amount| *amount >= 0)
                    .ok_or_else(|| PersistenceError::InternalServerError(Some("invalid wallet debit ledger delta".into())))?;
                let rows = diesel_async::RunQueryDsl::load::<WalletDebitAllocationRow>(
                    diesel::sql_query("SELECT component_ordinal,converted_amount_picos AS amount_picos FROM credit_settlement_component WHERE request_record_id=$1 AND converted_amount_picos IS NOT NULL ORDER BY component_ordinal")
                        .bind::<BigInt,_>(request_record_id),
                    &mut **conn,
                ).await.map_err(PersistenceError::from)?;
                let mut allocated = 0_i128;
                let mut components = Vec::with_capacity(rows.len());
                for row in rows {
                    if row.amount_picos < 0 {
                        return Err(PersistenceError::InternalServerError(Some("negative wallet debit component amount".into())));
                    }
                    allocated = allocated.checked_add(i128::from(row.amount_picos))
                        .ok_or_else(|| PersistenceError::InternalServerError(Some("wallet debit allocation overflow".into())))?;
                    components.push(RequestWalletDebitComponentV1 {
                        component_ordinal: row.component_ordinal,
                        amount_picos: row.amount_picos.to_string(),
                    });
                }
                let breakdown_complete = allocated == i128::from(debited_amount);
                if !breakdown_complete { components.clear(); }
                Ok(Some(RequestWalletDebitV1 {
                    account_currency_code: debit.account_currency_code,
                    amount_picos: debited_amount.to_string(),
                    components,
                    breakdown_complete,
                }))
            })
        })).await
    }

    pub async fn load_usd_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        amount_kind: &'static str,
    ) -> Result<Option<RequestUsdProjectionV3>, PersistenceError> {
        if !matches!(amount_kind, "VALUATION" | "WALLET_DEBIT") {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid USD amount kind".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let fact = diesel_async::RunQueryDsl::get_result::<UsdProjectionReadRow>(
                    diesel::sql_query("SELECT schema_version,source_coverage,usd_amount_picos FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2")
                        .bind::<BigInt,_>(request_record_id).bind::<Text,_>(amount_kind), &mut **conn)
                    .await.optional().map_err(PersistenceError::from)?;
                let Some(fact) = fact else { return Ok(None); };
                let components = diesel_async::RunQueryDsl::load::<UsdComponentReadRow>(
                    diesel::sql_query("SELECT component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,missing_reason FROM cost_usd_component WHERE request_record_id=$1 AND amount_kind=$2 ORDER BY component_ordinal")
                        .bind::<BigInt,_>(request_record_id).bind::<Text,_>(amount_kind), &mut **conn)
                    .await.map_err(PersistenceError::from)?;
                Ok(Some(RequestUsdProjectionV3 {
                    amount_kind: amount_kind.into(),
                    schema_version: fact.schema_version,
                    source_coverage: fact.source_coverage,
                    usd_amount_picos: fact.usd_amount_picos.map(|v| v.to_string()),
                    components: components.into_iter().map(|row| RequestUsdComponentV3 {
                        component_ordinal: row.component_ordinal,
                        source_currency_code: row.source_currency_code,
                        source_amount_picos: row.source_amount_picos.map(|v| v.to_string()),
                        usd_amount_picos: row.usd_amount_picos.map(|v| v.to_string()),
                        missing_reason: row.missing_reason,
                    }).collect(),
                }))
            })
        })).await
    }

    pub async fn load_diagnostics(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<RequestDiagnosticV2>, PersistenceError> {
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<DiagnosticRow>(diesel::sql_query("SELECT ordinal,code,component_ordinal,detail FROM request_diagnostic WHERE request_record_id=$1 ORDER BY ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| RequestDiagnosticV2 { ordinal: row.ordinal, code: row.code, component_ordinal: row.component_ordinal, detail: row.detail }).collect())
            })
        })).await
    }

    pub async fn rebuild_analysis_request(
        database: &DatabaseRuntime,
        request_record_id: i64,
        projection_epoch: i64,
        projected_at: i64,
    ) -> Result<(), PersistenceError> {
        database.run_projection_db(move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PersistenceError), async move |conn| {
                    let source = diesel_async::RunQueryDsl::get_result::<CountRow>(diesel::sql_query("SELECT COUNT(*) AS count FROM request_record WHERE record_id=$1").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    if source.count != 1 { return Err(PersistenceError::NotFound(Some("request projection source".into()))); }
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM cost_analysis_component_projection WHERE request_record_id=$1").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("DELETE FROM cost_analysis_request_projection WHERE request_record_id=$1").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("WITH wanted AS (SELECT $1 AS record_id) INSERT INTO cost_analysis_request_projection(request_record_id,projection_epoch,source_presence_mask,source_fingerprint,source_changed_at,projected_at,cost_event_at,api_key_id,logical_model_id,requested_model_namespace,requested_model_variant,downstream_protocol,request_operation,request_status,upstream_dispatched,usage_applicability,usage_completeness,usage_finality,rating_status,settlement_status,known_account_amount_picos,account_currency_code,component_count,unknown_component_count) SELECT r.record_id,$2,(CASE WHEN u.request_record_id IS NULL THEN 0 ELSE 1 END)+(CASE WHEN f.request_record_id IS NULL THEN 0 ELSE 2 END)+(CASE WHEN s.request_record_id IS NULL THEN 0 ELSE 4 END)+(CASE WHEN d.request_record_id IS NULL THEN 0 ELSE 8 END),r.evidence_content_sha256,r.persisted_at,$3,COALESCE(f.created_at,r.persisted_at),r.api_key_id,r.logical_model_id,r.requested_model_namespace,r.requested_model_variant,r.downstream_protocol,r.operation,r.status,CASE WHEN d.upstream_request_sent_at IS NULL THEN FALSE ELSE TRUE END,u.applicability,u.completeness,u.finality,f.status,s.status,s.converted_amount_picos,s.account_currency_code,(SELECT COUNT(*) FROM cost_component c WHERE c.request_record_id=r.record_id),(SELECT COUNT(*) FROM cost_component c WHERE c.request_record_id=r.record_id AND c.adjusted_subtotal_picos IS NULL) FROM request_record r JOIN wanted w ON w.record_id=r.record_id LEFT JOIN request_record_detail d ON d.request_record_id=r.record_id LEFT JOIN request_usage_fact u ON u.request_record_id=r.record_id LEFT JOIN cost_fact f ON f.request_record_id=r.record_id LEFT JOIN credit_settlement s ON s.request_record_id=r.record_id").bind::<BigInt,_>(request_record_id).bind::<BigInt,_>(projection_epoch).bind::<BigInt,_>(projected_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO cost_analysis_component_projection(request_record_id,component_ordinal,component_role,provider_id,model_id,billing_scene,rating_status,source_currency_code,source_amount_picos,account_amount_picos) SELECT c.request_record_id,c.component_ordinal,e.component_role,e.provider_id,e.model_id,c.billing_scene,c.status,c.currency_code,c.adjusted_subtotal_picos,s.converted_amount_picos FROM cost_component c JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN credit_settlement_component s ON s.request_record_id=c.request_record_id AND s.component_ordinal=c.component_ordinal WHERE c.request_record_id=$1").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    Ok(())
            })
        })).await
    }

    pub async fn pending_analysis_request_ids(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        limit: i64,
    ) -> Result<Vec<i64>, PersistenceError> {
        if from_ms < 0 || from_ms >= to_ms || !(1..=5_000).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid analysis scan".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<IdRow>(diesel::sql_query("SELECT r.record_id AS id FROM request_record r LEFT JOIN cost_analysis_request_projection p ON p.request_record_id=r.record_id WHERE p.request_record_id IS NULL AND r.received_at >= $1 AND r.received_at < $2 ORDER BY r.received_at,r.record_id LIMIT $3").bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms).bind::<BigInt,_>(limit), &mut **conn).await.map(|rows| rows.into_iter().map(|row| row.id).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn ensure_usd_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        created_at: i64,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        let valuation =
            Self::ensure_valuation_usd_projection(database, request_record_id, created_at).await?;
        let wallet =
            Self::ensure_wallet_usd_projection(database, request_record_id, created_at).await?;
        Ok(
            if matches!(valuation, MetricIngestOutcomeV2::Inserted)
                || matches!(wallet, Some(MetricIngestOutcomeV2::Inserted))
            {
                MetricIngestOutcomeV2::Inserted
            } else {
                MetricIngestOutcomeV2::Existing
            },
        )
    }

    /// Backfill may append a wallet kind beside frozen V2/V3 valuation evidence.
    /// It must not resolve FX again for an already frozen valuation row.
    pub async fn ensure_missing_usd_projections(
        database: &DatabaseRuntime,
        request_record_id: i64,
        created_at: i64,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        let valuation_missing = Self::load_usd_projection(database, request_record_id, "VALUATION")
            .await?
            .is_none();
        let wallet_missing = Self::load_usd_projection(database, request_record_id, "WALLET_DEBIT")
            .await?
            .is_none();
        let valuation = if valuation_missing {
            Self::ensure_valuation_usd_projection(database, request_record_id, created_at).await?
        } else {
            MetricIngestOutcomeV2::Existing
        };
        let wallet = if wallet_missing {
            Self::ensure_wallet_usd_projection(database, request_record_id, created_at).await?
        } else {
            None
        };
        Ok(
            if matches!(valuation, MetricIngestOutcomeV2::Inserted)
                || matches!(wallet, Some(MetricIngestOutcomeV2::Inserted))
            {
                MetricIngestOutcomeV2::Inserted
            } else {
                MetricIngestOutcomeV2::Existing
            },
        )
    }

    /// Test-only access to the two existing independent append transactions.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_ensure_usd_projection_kind(
        database: &DatabaseRuntime,
        request_record_id: i64,
        kind: &'static str,
        created_at: i64,
    ) -> Result<(), PersistenceError> {
        match kind {
            "VALUATION" => {
                Self::ensure_valuation_usd_projection(database, request_record_id, created_at)
                    .await?;
            }
            "WALLET_DEBIT" => {
                Self::ensure_wallet_usd_projection(database, request_record_id, created_at).await?;
            }
            _ => {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid test USD kind".into(),
                )));
            }
        }
        Ok(())
    }

    async fn ensure_valuation_usd_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        created_at: i64,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        let legacy = database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<UsdVersionRow>(diesel::sql_query("SELECT schema_version FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind='VALUATION'").bind::<BigInt,_>(request_record_id), &mut **conn).await.optional().map_err(PersistenceError::from)
            })
        })).await?;
        if matches!(legacy, Some(UsdVersionRow { schema_version: 2 })) {
            return Ok(MetricIngestOutcomeV2::Existing);
        }
        let rows = database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::load::<UsdSourceRow>(diesel::sql_query("SELECT f.pricing_at,f.input_fingerprint AS cost_input_fingerprint,f.canonical_sha256 AS cost_canonical_sha256,c.billing_mode,c.component_ordinal,c.currency_code AS source_currency_code,c.adjusted_subtotal_picos AS source_amount_picos FROM cost_component c JOIN cost_fact f ON f.request_record_id=c.request_record_id WHERE c.request_record_id=$1 ORDER BY c.component_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)
            })
        })).await?;
        if rows.is_empty() {
            return Err(PersistenceError::NotFound(Some(
                "cost components for USD projection".into(),
            )));
        }
        let mut components = Vec::with_capacity(rows.len());
        let mut known_total = 0_i64;
        let mut known_count = 0_usize;
        let mut fingerprint = Sha256::new();
        fingerprint.update(b"CYDER_USD_V3\0VALUATION\0");
        fingerprint.update(request_record_id.to_be_bytes());
        for mut row in rows {
            fingerprint.update(row.billing_mode.as_bytes());
            if row.billing_mode == "FREE" {
                row.source_amount_picos = None;
            }
            fingerprint.update(&row.cost_input_fingerprint);
            fingerprint.update(&row.cost_canonical_sha256);
            fingerprint.update(row.component_ordinal.to_be_bytes());
            if let Some(value) = row.source_currency_code.as_deref() {
                fingerprint.update(value.as_bytes());
            }
            if let Some(value) = row.source_amount_picos {
                fingerprint.update(value.to_be_bytes());
            }
            let direct_usd = row.source_currency_code.as_deref() == Some("USD");
            let mut fx_rate_fact_id = None;
            let mut fx_numerator = None;
            let mut fx_denominator = None;
            let usd_amount_picos = if direct_usd {
                fx_numerator = Some(1);
                fx_denominator = Some(1);
                row.source_amount_picos
            } else if row.source_amount_picos == Some(0) && row.source_currency_code.is_some() {
                Some(0)
            } else if let (Some(currency), Some(amount)) =
                (row.source_currency_code.as_deref(), row.source_amount_picos)
            {
                let source =
                    cyder_domain::cost::rate_card::CurrencyCode::parse(currency).map_err(|_| {
                        PersistenceError::DatabaseFatal(Some("invalid CostFact currency".into()))
                    })?;
                match FxRateRepository::resolve(
                    database,
                    source,
                    cyder_domain::cost::rate_card::CurrencyCode::parse("USD").map_err(|_| {
                        PersistenceError::DatabaseFatal(Some("invalid USD currency".into()))
                    })?,
                    row.pricing_at,
                )
                .await
                {
                    Ok(snapshot) => {
                        fx_rate_fact_id = Some(snapshot.fact_id);
                        fx_numerator = Some(snapshot.ratio.numerator());
                        fx_denominator = Some(snapshot.ratio.denominator());
                        Some(snapshot.convert_picos(amount).map_err(|_| {
                            PersistenceError::InternalServerError(Some(
                                "USD projection conversion overflow".into(),
                            ))
                        })?)
                    }
                    Err(
                        FxRateRepositoryError::PairMissing { .. }
                        | FxRateRepositoryError::GlobalRateMissing { .. },
                    ) => None,
                    Err(error) => {
                        return Err(PersistenceError::InternalServerError(Some(format!(
                            "USD FX resolution failed: {error}"
                        ))));
                    }
                }
            } else {
                None
            };
            fingerprint.update(row.pricing_at.to_be_bytes());
            if let Some(value) = fx_rate_fact_id {
                fingerprint.update(value.to_be_bytes());
            }
            if let Some(value) = fx_numerator {
                fingerprint.update(value.to_be_bytes());
            }
            if let Some(value) = fx_denominator {
                fingerprint.update(value.to_be_bytes());
            }
            if let Some(value) = usd_amount_picos {
                known_total = known_total.checked_add(value).ok_or_else(|| {
                    PersistenceError::InternalServerError(Some("USD projection overflow".into()))
                })?;
                known_count += 1;
            }
            let missing_reason = if row.source_amount_picos.is_none() {
                Some("SOURCE_AMOUNT_UNKNOWN".to_string())
            } else if row.source_currency_code.is_none() {
                Some("SOURCE_CURRENCY_UNKNOWN".to_string())
            } else {
                usd_amount_picos
                    .is_none()
                    .then(|| "USD_FX_UNAVAILABLE".to_string())
            };
            components.push(UsdComponentInputV2 {
                component_ordinal: row.component_ordinal,
                source_currency_code: row.source_currency_code,
                source_amount_picos: row.source_amount_picos,
                fx_rate_fact_id,
                fx_numerator,
                fx_denominator,
                usd_amount_picos,
                missing_reason,
            });
        }
        let source_coverage = if known_count == components.len() {
            "COMPLETE"
        } else if known_count == 0 {
            "UNAVAILABLE"
        } else {
            "PARTIAL"
        }
        .to_string();
        let input_fingerprint = fingerprint.finalize().to_vec();
        let canonical_sha256 = Sha256::digest(&input_fingerprint).to_vec();
        Self::persist_usd_projection_kind(
            database,
            UsdProjectionInputV2 {
                request_record_id,
                source_coverage,
                usd_amount_picos: (known_count == components.len()).then_some(known_total),
                input_fingerprint,
                canonical_sha256,
                capture_source: "HOME_USAGE_SERVICE".into(),
                created_at,
                components,
            },
            "VALUATION",
            3,
        )
        .await
    }

    async fn ensure_wallet_usd_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        created_at: i64,
    ) -> Result<Option<MetricIngestOutcomeV2>, PersistenceError> {
        let (header, rows) = database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let header = diesel_async::RunQueryDsl::get_result::<WalletUsdHeaderRow>(
                    diesel::sql_query("SELECT f.pricing_at,f.input_fingerprint AS cost_input_fingerprint,f.canonical_sha256 AS cost_canonical_sha256,s.schema_version AS settlement_schema_version,s.api_key_id AS settlement_api_key_id,s.credit_account_id AS settlement_credit_account_id,s.status AS settlement_status,s.account_currency_code,s.converted_amount_picos AS settled_amount_picos,s.unknown_exposure_added,s.failure_reason,s.created_at AS settlement_created_at,t.id AS debit_id,t.amount_picos AS debit_amount_picos,t.credit_account_id AS debit_credit_account_id,t.created_at AS debit_created_at,a.currency_code AS ledger_currency_code FROM credit_settlement s JOIN cost_fact f ON f.request_record_id=s.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_account a ON a.id=t.credit_account_id WHERE s.request_record_id=$1")
                        .bind::<BigInt,_>(request_record_id), &mut **conn).await.optional().map_err(PersistenceError::from)?;
                let rows = if header.is_some() {
                    diesel_async::RunQueryDsl::load::<WalletUsdComponentRow>(diesel::sql_query("SELECT component_ordinal,source_currency_code,source_amount_picos,fx_kind,fx_rate_fact_id,fx_numerator,fx_denominator,account_currency_code,converted_amount_picos,issue_code FROM credit_settlement_component WHERE request_record_id=$1 ORDER BY component_ordinal").bind::<BigInt,_>(request_record_id), &mut **conn).await.map_err(PersistenceError::from)?
                } else { Vec::new() };
                Ok((header,rows))
            })
        })).await?;
        let Some(header) = header else {
            return Ok(None);
        };
        let actual_debit = match header.debit_amount_picos {
            Some(amount) if amount < 0 => amount.checked_neg().ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some("wallet debit overflow".into()))
            })?,
            Some(_) => {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid wallet debit ledger delta".into(),
                )));
            }
            None if header.settlement_status == "SETTLED"
                && header.settled_amount_picos == Some(0) =>
            {
                0
            }
            None => return Ok(None),
        };
        if header.settled_amount_picos != Some(actual_debit) {
            return Err(PersistenceError::DatabaseFatal(Some(
                "wallet debit differs from settlement".into(),
            )));
        }
        if header.debit_id.is_some()
            && header.debit_credit_account_id != header.settlement_credit_account_id
        {
            return Err(PersistenceError::DatabaseFatal(Some(
                "wallet debit account differs from settlement".into(),
            )));
        }
        let account_currency = header.account_currency_code.as_deref().ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("wallet debit lacks account currency".into()))
        })?;
        if let Some(ledger_currency) = header.ledger_currency_code.as_deref() {
            if ledger_currency != account_currency {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "wallet debit account currency mismatch".into(),
                )));
            }
        }
        let mut allocated = 0_i64;
        let mut components = Vec::new();
        let mut known_usd = 0_i64;
        let mut usd_known_count = 0_usize;
        let mut fingerprint = Sha256::new();
        fingerprint.update(b"CYDER_USD_V3\0WALLET_DEBIT\0");
        fingerprint.update(request_record_id.to_be_bytes());
        fingerprint.update(header.pricing_at.to_be_bytes());
        fingerprint.update(&header.cost_input_fingerprint);
        fingerprint.update(&header.cost_canonical_sha256);
        fingerprint.update(header.settlement_schema_version.to_be_bytes());
        fingerprint.update(header.settlement_api_key_id.to_be_bytes());
        hash_usd_optional_i64(&mut fingerprint, header.settlement_credit_account_id);
        hash_usd_optional_text(&mut fingerprint, Some(&header.settlement_status));
        fingerprint.update(header.settlement_created_at.to_be_bytes());
        hash_usd_optional_text(&mut fingerprint, Some(account_currency));
        hash_usd_optional_i64(&mut fingerprint, header.settled_amount_picos);
        fingerprint.update([u8::from(header.unknown_exposure_added)]);
        hash_usd_optional_text(&mut fingerprint, header.failure_reason.as_deref());
        fingerprint.update(actual_debit.to_be_bytes());
        hash_usd_optional_i64(&mut fingerprint, header.debit_id);
        hash_usd_optional_i64(&mut fingerprint, header.debit_amount_picos);
        hash_usd_optional_i64(&mut fingerprint, header.debit_credit_account_id);
        hash_usd_optional_i64(&mut fingerprint, header.debit_created_at);
        for row in rows {
            fingerprint.update(row.component_ordinal.to_be_bytes());
            hash_usd_optional_text(&mut fingerprint, row.source_currency_code.as_deref());
            hash_usd_optional_i64(&mut fingerprint, row.source_amount_picos);
            hash_usd_optional_text(&mut fingerprint, row.fx_kind.as_deref());
            hash_usd_optional_i64(&mut fingerprint, row.fx_rate_fact_id);
            hash_usd_optional_i64(&mut fingerprint, row.fx_numerator);
            hash_usd_optional_i64(&mut fingerprint, row.fx_denominator);
            hash_usd_optional_text(&mut fingerprint, row.account_currency_code.as_deref());
            hash_usd_optional_i64(&mut fingerprint, row.converted_amount_picos);
            hash_usd_optional_text(&mut fingerprint, row.issue_code.as_deref());
            let Some(amount) = row.converted_amount_picos else {
                continue;
            };
            if amount < 0 || row.account_currency_code.as_deref() != Some(account_currency) {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "invalid wallet settlement component".into(),
                )));
            }
            allocated = allocated.checked_add(amount).ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "wallet settlement allocation overflow".into(),
                ))
            })?;
            let mut fx_rate_fact_id = None;
            let mut fx_numerator = None;
            let mut fx_denominator = None;
            let usd_amount_picos = if account_currency == "USD" {
                fx_numerator = Some(1);
                fx_denominator = Some(1);
                Some(amount)
            } else if amount == 0 {
                Some(0)
            } else {
                let source = cyder_domain::cost::rate_card::CurrencyCode::parse(account_currency)
                    .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some("invalid wallet account currency".into()))
                })?;
                let usd =
                    cyder_domain::cost::rate_card::CurrencyCode::parse("USD").map_err(|_| {
                        PersistenceError::DatabaseFatal(Some("invalid USD currency".into()))
                    })?;
                match FxRateRepository::resolve(database, source, usd, header.pricing_at).await {
                    Ok(snapshot) => {
                        fx_rate_fact_id = Some(snapshot.fact_id);
                        fx_numerator = Some(snapshot.ratio.numerator());
                        fx_denominator = Some(snapshot.ratio.denominator());
                        Some(snapshot.convert_picos(amount).map_err(|_| {
                            PersistenceError::InternalServerError(Some(
                                "wallet USD conversion overflow".into(),
                            ))
                        })?)
                    }
                    Err(
                        FxRateRepositoryError::PairMissing { .. }
                        | FxRateRepositoryError::GlobalRateMissing { .. },
                    ) => None,
                    Err(error) => {
                        return Err(PersistenceError::InternalServerError(Some(format!(
                            "wallet USD FX resolution failed: {error}"
                        ))));
                    }
                }
            };
            fingerprint.update(fx_rate_fact_id.unwrap_or_default().to_be_bytes());
            fingerprint.update(fx_numerator.unwrap_or_default().to_be_bytes());
            fingerprint.update(fx_denominator.unwrap_or_default().to_be_bytes());
            if let Some(usd) = usd_amount_picos {
                known_usd = known_usd.checked_add(usd).ok_or_else(|| {
                    PersistenceError::InternalServerError(Some("wallet USD sum overflow".into()))
                })?;
                usd_known_count += 1;
            }
            components.push(UsdComponentInputV2 {
                component_ordinal: row.component_ordinal,
                source_currency_code: Some(account_currency.to_owned()),
                source_amount_picos: Some(amount),
                fx_rate_fact_id,
                fx_numerator,
                fx_denominator,
                usd_amount_picos,
                missing_reason: usd_amount_picos
                    .is_none()
                    .then(|| "USD_FX_UNAVAILABLE".into()),
            });
        }
        if allocated != actual_debit {
            return Err(PersistenceError::DatabaseFatal(Some(
                "wallet debit component sum mismatch".into(),
            )));
        }
        let source_coverage = if usd_known_count == components.len() {
            "COMPLETE"
        } else if usd_known_count == 0 {
            "UNAVAILABLE"
        } else {
            "PARTIAL"
        };
        let input_fingerprint = fingerprint.finalize().to_vec();
        let canonical_sha256 = Sha256::digest(&input_fingerprint).to_vec();
        let outcome = Self::persist_usd_projection_kind(
            database,
            UsdProjectionInputV2 {
                request_record_id,
                source_coverage: source_coverage.into(),
                usd_amount_picos: (usd_known_count == components.len()).then_some(known_usd),
                input_fingerprint,
                canonical_sha256,
                capture_source: "HOME_USAGE_SERVICE".into(),
                created_at,
                components,
            },
            "WALLET_DEBIT",
            3,
        )
        .await?;
        Ok(Some(outcome))
    }

    pub async fn persist_usd_projection(
        database: &DatabaseRuntime,
        input: UsdProjectionInputV2,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        Self::persist_usd_projection_kind(database, input, "VALUATION", 2).await
    }

    async fn persist_usd_projection_kind(
        database: &DatabaseRuntime,
        input: UsdProjectionInputV2,
        amount_kind: &'static str,
        schema_version: i64,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        if input.request_record_id <= 0
            || input
                .components
                .iter()
                .any(|item| item.component_ordinal < 0)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid USD projection".into(),
            )));
        }
        let statistics_epoch = statistics_epoch(database);
        let summary_enabled = database.statistics_summary_enabled();
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, write_transaction(PersistenceError), async move |conn| {
                    if statistics_epoch == crate::statistics::STATISTICS_SCHEMA_EPOCH {crate::statistics::lock_projection_source(conn,input.request_record_id,postgres).await?;}
                    if summary_enabled {crate::statistics::summary::prelock_shards(conn,&[input.request_record_id],postgres).await?;}
                    let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query("SELECT input_fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2").bind::<BigInt,_>(input.request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.optional().map_err(PersistenceError::from)?;
                    if let Some(existing) = existing {
                        return if existing.input_fingerprint == input.input_fingerprint { Ok(MetricIngestOutcomeV2::Existing) } else { Err(PersistenceError::DatabaseDup(Some("USD projection fingerprint conflict".into()))) };
                    }
                    let inserted = diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(request_record_id,amount_kind) DO NOTHING").bind::<BigInt,_>(input.request_record_id).bind::<BigInt,_>(schema_version).bind::<Text,_>(&input.source_coverage).bind::<Nullable<BigInt>,_>(input.usd_amount_picos).bind::<Binary,_>(input.input_fingerprint.clone()).bind::<Binary,_>(input.canonical_sha256).bind::<Text,_>(&input.capture_source).bind::<BigInt,_>(input.created_at).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
                    if inserted == 0 {
                        let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query("SELECT input_fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2").bind::<BigInt,_>(input.request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
                        return if existing.input_fingerprint == input.input_fingerprint { Ok(MetricIngestOutcomeV2::Existing) } else { Err(PersistenceError::DatabaseDup(Some("USD projection fingerprint conflict".into()))) };
                    }
                    for item in input.components {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_rate_fact_id,fx_numerator,fx_denominator,usd_amount_picos,missing_reason,amount_kind) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind::<BigInt,_>(input.request_record_id).bind::<BigInt,_>(item.component_ordinal).bind::<Nullable<Text>,_>(item.source_currency_code).bind::<Nullable<BigInt>,_>(item.source_amount_picos).bind::<Nullable<BigInt>,_>(item.fx_rate_fact_id).bind::<Nullable<BigInt>,_>(item.fx_numerator).bind::<Nullable<BigInt>,_>(item.fx_denominator).bind::<Nullable<BigInt>,_>(item.usd_amount_picos).bind::<Nullable<Text>,_>(item.missing_reason).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    let marker_kind = match amount_kind {
                        "VALUATION" => "VALUATION_USD",
                        "WALLET_DEBIT" => "WALLET_USD",
                        _ => return Err(PersistenceError::DatabaseFatal(Some("invalid USD statistics kind".into()))),
                    };
                    diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'MONEY',$2,{statistics_epoch},$3,'PENDING',$4) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                        .bind::<BigInt,_>(input.request_record_id).bind::<Text,_>(marker_kind).bind::<Binary,_>(&input.input_fingerprint).bind::<BigInt,_>(input.created_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    Ok(MetricIngestOutcomeV2::Inserted)
            })
        })).await
    }

    pub async fn usd_backfill_upper_bound(
        database: &DatabaseRuntime,
    ) -> Result<Option<UsdBackfillCursorV2>, PersistenceError> {
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let row = diesel_async::RunQueryDsl::get_result::<CursorRow>(
                            diesel::sql_query("SELECT f.created_at AS received_at,f.request_record_id AS record_id FROM cost_fact f LEFT JOIN cost_usd_fact v ON v.request_record_id=f.request_record_id AND v.amount_kind='VALUATION' LEFT JOIN cost_usd_fact w ON w.request_record_id=f.request_record_id AND w.amount_kind='WALLET_DEBIT' LEFT JOIN credit_settlement s ON s.request_record_id=f.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=f.request_record_id AND t.kind='COST_DEBIT' WHERE v.request_record_id IS NULL OR (w.request_record_id IS NULL AND (t.id IS NOT NULL OR (s.status='SETTLED' AND s.converted_amount_picos=0))) ORDER BY f.created_at DESC,f.request_record_id DESC LIMIT 1"),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(PersistenceError::from)?;
                        Ok(row.and_then(|row| row.received_at.zip(row.record_id)).map(
                            |(created_at, request_record_id)| UsdBackfillCursorV2 {
                                created_at,
                                request_record_id,
                            },
                        ))
                    })
                })
            })
            .await
    }

    pub async fn create_usd_backfill_run(
        database: &DatabaseRuntime,
        run_id: String,
        upper: UsdBackfillCursorV2,
        started_at: i64,
    ) -> Result<UsdBackfillRunStateV2, PersistenceError> {
        if run_id.is_empty()
            || run_id.len() > 64
            || upper.created_at < 0
            || upper.request_record_id <= 0
            || started_at < 0
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid USD backfill run".into(),
            )));
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO cost_usd_backfill_run(run_id,status,scan_upper_created_at,scan_upper_request_record_id,cursor_created_at,cursor_request_record_id,scanned_count,succeeded_count,skipped_count,failed_count,started_at,finished_at,error_code,updated_at) VALUES($1,'RUNNING',$2,$3,NULL,NULL,0,0,0,0,$4,NULL,NULL,$4)")
                                .bind::<Text, _>(&run_id)
                                .bind::<BigInt, _>(upper.created_at)
                                .bind::<BigInt, _>(upper.request_record_id)
                                .bind::<BigInt, _>(started_at),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        Ok(UsdBackfillRunStateV2 {
                            run_id,
                            status: "RUNNING".into(),
                            upper,
                            cursor: None,
                            scanned_count: 0,
                            succeeded_count: 0,
                            skipped_count: 0,
                            failed_count: 0,
                            started_at,
                            finished_at: None,
                            error_code: None,
                            updated_at: started_at,
                        })
                    })
                })
            })
            .await
    }

    pub async fn update_usd_backfill_run(
        database: &DatabaseRuntime,
        run: UsdBackfillRunStateV2,
    ) -> Result<(), PersistenceError> {
        if run.run_id.is_empty()
            || run.scanned_count < 0
            || run.succeeded_count < 0
            || run.skipped_count < 0
            || run.failed_count < 0
            || run.updated_at < run.started_at
            || !matches!(
                run.status.as_str(),
                "RUNNING" | "COMPLETED" | "COMPLETED_WITH_ERRORS" | "INTERRUPTED"
            )
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid USD backfill progress".into(),
            )));
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let affected = diesel_async::RunQueryDsl::execute(
                            // SQLite numbers named $N parameters by first
                            // occurrence. Keep appearance and bind order equal
                            // for the same statement on both engines.
                            diesel::sql_query("UPDATE cost_usd_backfill_run SET status=$1,cursor_created_at=$2,cursor_request_record_id=$3,scanned_count=$4,succeeded_count=$5,skipped_count=$6,failed_count=$7,finished_at=$8,error_code=$9,updated_at=$10 WHERE run_id=$11")
                                .bind::<Text, _>(&run.status)
                                .bind::<Nullable<BigInt>, _>(run.cursor.map(|value| value.created_at))
                                .bind::<Nullable<BigInt>, _>(run.cursor.map(|value| value.request_record_id))
                                .bind::<BigInt, _>(run.scanned_count)
                                .bind::<BigInt, _>(run.succeeded_count)
                                .bind::<BigInt, _>(run.skipped_count)
                                .bind::<BigInt, _>(run.failed_count)
                                .bind::<Nullable<BigInt>, _>(run.finished_at)
                                .bind::<Nullable<Text>, _>(run.error_code.as_deref())
                                .bind::<BigInt, _>(run.updated_at)
                                .bind::<Text, _>(&run.run_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected == 1 {
                            Ok(())
                        } else {
                            Err(PersistenceError::NotFound(Some(
                                "USD backfill run".into(),
                            )))
                        }
                    })
                })
            })
            .await
    }

    pub async fn latest_usd_backfill_run(
        database: &DatabaseRuntime,
        running_only: bool,
    ) -> Result<Option<UsdBackfillRunStateV2>, PersistenceError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let query = if running_only {
                            "SELECT run_id,status,scan_upper_created_at,scan_upper_request_record_id,cursor_created_at,cursor_request_record_id,scanned_count,succeeded_count,skipped_count,failed_count,started_at,finished_at,error_code,updated_at FROM cost_usd_backfill_run WHERE status='RUNNING' ORDER BY started_at DESC,run_id DESC LIMIT 1"
                        } else {
                            "SELECT run_id,status,scan_upper_created_at,scan_upper_request_record_id,cursor_created_at,cursor_request_record_id,scanned_count,succeeded_count,skipped_count,failed_count,started_at,finished_at,error_code,updated_at FROM cost_usd_backfill_run ORDER BY started_at DESC,run_id DESC LIMIT 1"
                        };
                        diesel_async::RunQueryDsl::get_result::<UsdBackfillRunRow>(
                            diesel::sql_query(query),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(PersistenceError::from)?
                        .map(TryInto::try_into)
                        .transpose()
                    })
                })
            })
            .await
    }

    pub async fn scan_usd_backfill(
        database: &DatabaseRuntime,
        upper: UsdBackfillCursorV2,
        after: Option<UsdBackfillCursorV2>,
        limit: i64,
    ) -> Result<Vec<UsdBackfillCandidateV2>, PersistenceError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid USD scan limit".into(),
            )));
        }
        database.run_db(DatabaseWorkload::Background, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let rows = diesel_async::RunQueryDsl::load::<BackfillRow>(diesel::sql_query("SELECT f.request_record_id,f.created_at AS cost_created_at FROM cost_fact f LEFT JOIN cost_usd_fact v ON v.request_record_id=f.request_record_id AND v.amount_kind='VALUATION' LEFT JOIN cost_usd_fact w ON w.request_record_id=f.request_record_id AND w.amount_kind='WALLET_DEBIT' LEFT JOIN credit_settlement s ON s.request_record_id=f.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=f.request_record_id AND t.kind='COST_DEBIT' WHERE (v.request_record_id IS NULL OR (w.request_record_id IS NULL AND (t.id IS NOT NULL OR (s.status='SETTLED' AND s.converted_amount_picos=0)))) AND (f.created_at<$1 OR (f.created_at=$1 AND f.request_record_id<=$2)) AND ($3 IS NULL OR f.created_at>$3 OR (f.created_at=$3 AND f.request_record_id>$4)) ORDER BY f.created_at,f.request_record_id LIMIT $5").bind::<BigInt,_>(upper.created_at).bind::<BigInt,_>(upper.request_record_id).bind::<Nullable<BigInt>,_>(after.map(|v|v.created_at)).bind::<Nullable<BigInt>,_>(after.map(|v|v.request_record_id)).bind::<BigInt,_>(limit), &mut **conn).await.map_err(PersistenceError::from)?;
                Ok(rows.into_iter().map(|row| UsdBackfillCandidateV2 { request_record_id: row.request_record_id, cost_created_at: row.cost_created_at }).collect())
            })
        })).await
    }

    pub async fn ingest_metrics(
        database: &DatabaseRuntime,
        request_record_id: i64,
        ingested_at: i64,
    ) -> Result<MetricIngestOutcomeV2, PersistenceError> {
        database.run_projection_db(move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(PersistenceError), async move |conn| {
                    let inserted = diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO metric_ingested_request_record(request_record_id,ingested_at) VALUES($1,$2) ON CONFLICT(request_record_id) DO NOTHING").bind::<BigInt,_>(request_record_id).bind::<BigInt,_>(ingested_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    if inserted == 0 { return Ok(MetricIngestOutcomeV2::Existing); }
                    let source = diesel_async::RunQueryDsl::get_result::<ApiKeyTimeRow>(diesel::sql_query("SELECT api_key_id,received_at FROM request_record WHERE record_id=$1").bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    let bucket = source.received_at - source.received_at.rem_euclid(60_000);
                    for (scope_type, scope_id, scope_label) in [("GLOBAL".to_string(), "all".to_string(), "All requests".to_string()), ("API_KEY".to_string(), source.api_key_id.to_string(), source.api_key_id.to_string())] {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query("WITH wanted AS (SELECT $1 AS record_id) INSERT INTO metric_request_rollup_minute(bucket_start_ms,scope_type,scope_id,scope_label,label_received_at,label_request_record_id,request_count,success_count,error_count,cancelled_count,time_to_first_response_body_sum_ms,time_to_first_response_body_count,ttft_sum_ms,ttft_count,total_latency_sum_ms,total_latency_count,created_at,updated_at) SELECT $2,$3,$4,$5,r.received_at,r.record_id,1,CASE WHEN r.status='SUCCESS' THEN 1 ELSE 0 END,CASE WHEN r.status='ERROR' THEN 1 ELSE 0 END,CASE WHEN r.status='CANCELLED' THEN 1 ELSE 0 END,COALESCE(r.first_response_body_after_ms,0),CASE WHEN r.first_response_body_after_ms IS NULL THEN 0 ELSE 1 END,COALESCE(r.first_token_after_ms,0),CASE WHEN r.first_token_after_ms IS NULL THEN 0 ELSE 1 END,r.total_duration_ms,1,$6,$6 FROM request_record r JOIN wanted w ON w.record_id=r.record_id WHERE TRUE ON CONFLICT(bucket_start_ms,scope_type,scope_id) DO UPDATE SET request_count=metric_request_rollup_minute.request_count+excluded.request_count,success_count=metric_request_rollup_minute.success_count+excluded.success_count,error_count=metric_request_rollup_minute.error_count+excluded.error_count,cancelled_count=metric_request_rollup_minute.cancelled_count+excluded.cancelled_count,time_to_first_response_body_sum_ms=metric_request_rollup_minute.time_to_first_response_body_sum_ms+excluded.time_to_first_response_body_sum_ms,time_to_first_response_body_count=metric_request_rollup_minute.time_to_first_response_body_count+excluded.time_to_first_response_body_count,ttft_sum_ms=metric_request_rollup_minute.ttft_sum_ms+excluded.ttft_sum_ms,ttft_count=metric_request_rollup_minute.ttft_count+excluded.ttft_count,total_latency_sum_ms=metric_request_rollup_minute.total_latency_sum_ms+excluded.total_latency_sum_ms,total_latency_count=metric_request_rollup_minute.total_latency_count+excluded.total_latency_count,updated_at=excluded.updated_at").bind::<BigInt,_>(request_record_id).bind::<BigInt,_>(bucket).bind::<Text,_>(scope_type).bind::<Text,_>(scope_id).bind::<Text,_>(scope_label).bind::<BigInt,_>(ingested_at), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("WITH wanted AS (SELECT $1 AS record_id) INSERT INTO metric_usage_rollup_minute(bucket_start_ms,scope_type,scope_id,measure,direction,modality,cache_kind,purpose,accounting_scope,known_quantity_sum,known_count,unknown_count,partial_fact_count,non_final_fact_count) SELECT $2,'GLOBAL','all',q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.observation_scope,CAST(SUM(CASE WHEN q.availability='KNOWN' THEN q.quantity ELSE 0 END) AS BIGINT),SUM(CASE WHEN q.availability='KNOWN' THEN 1 ELSE 0 END),SUM(CASE WHEN q.availability='UNKNOWN' THEN 1 ELSE 0 END),CASE WHEN u.completeness='PARTIAL' THEN 1 ELSE 0 END,CASE WHEN u.finality='NON_FINAL' THEN 1 ELSE 0 END FROM request_usage_quantity q JOIN wanted w ON w.record_id=q.request_record_id JOIN request_usage_fact u ON u.request_record_id=q.request_record_id GROUP BY q.measure,q.direction,q.modality,q.cache_kind,q.purpose,q.observation_scope,u.completeness,u.finality ON CONFLICT(bucket_start_ms,scope_type,scope_id,measure,direction,modality,cache_kind,purpose,accounting_scope) DO UPDATE SET known_quantity_sum=metric_usage_rollup_minute.known_quantity_sum+excluded.known_quantity_sum,known_count=metric_usage_rollup_minute.known_count+excluded.known_count,unknown_count=metric_usage_rollup_minute.unknown_count+excluded.unknown_count,partial_fact_count=metric_usage_rollup_minute.partial_fact_count+excluded.partial_fact_count,non_final_fact_count=metric_usage_rollup_minute.non_final_fact_count+excluded.non_final_fact_count").bind::<BigInt,_>(request_record_id).bind::<BigInt,_>(bucket), &mut *conn).await.map_err(PersistenceError::from)?;
                    Ok(MetricIngestOutcomeV2::Inserted)
            })
        })).await
    }

    pub async fn clear_metrics_range_for_repair(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        request_limit: i64,
    ) -> Result<MetricRepairDeleteV2, PersistenceError> {
        if from_ms < 0 || from_ms >= to_ms || !(1..=5_000).contains(&request_limit) {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid metric repair range".into(),
            )));
        }
        let bucket_start = from_ms - from_ms.rem_euclid(60_000);
        let bucket_end = to_ms.checked_add(59_999).ok_or_else(|| {
            PersistenceError::ParamInvalid(Some("metric repair range overflow".into()))
        })? / 60_000
            * 60_000;
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_, PersistenceError, _>(async move |conn| {
                    let count = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query("SELECT COUNT(*) AS count FROM request_record WHERE received_at >= $1 AND received_at < $2")
                            .bind::<BigInt, _>(bucket_start)
                            .bind::<BigInt, _>(bucket_end),
                        &mut *conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?
                    .count;
                    if count > request_limit {
                        return Err(PersistenceError::ParamInvalid(Some(
                            "metric repair range exceeds the requested limit".into(),
                        )));
                    }
                    let deleted_ingest_markers = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("DELETE FROM metric_ingested_request_record WHERE request_record_id IN (SELECT record_id FROM request_record WHERE received_at >= $1 AND received_at < $2)")
                            .bind::<BigInt, _>(bucket_start)
                            .bind::<BigInt, _>(bucket_end),
                        &mut *conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    let deleted_request_rollups = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("DELETE FROM metric_request_rollup_minute WHERE bucket_start_ms >= $1 AND bucket_start_ms < $2")
                            .bind::<BigInt, _>(bucket_start)
                            .bind::<BigInt, _>(bucket_end),
                        &mut *conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    let deleted_usage_rollups = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("DELETE FROM metric_usage_rollup_minute WHERE bucket_start_ms >= $1 AND bucket_start_ms < $2")
                            .bind::<BigInt, _>(bucket_start)
                            .bind::<BigInt, _>(bucket_end),
                        &mut *conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    Ok(MetricRepairDeleteV2 {
                        request_count: count,
                        deleted_ingest_markers,
                        deleted_request_rollups,
                        deleted_usage_rollups,
                    })
                }).await
            })
        })).await
    }

    pub async fn stat_from_facts(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<RequestStatV2, PersistenceError> {
        load_stat(database, "SELECT COUNT(*) AS request_count,COALESCE(SUM(CASE WHEN status='SUCCESS' THEN 1 ELSE 0 END),0) AS success_count,COALESCE(SUM(CASE WHEN status='ERROR' THEN 1 ELSE 0 END),0) AS error_count,COALESCE(SUM(CASE WHEN status='CANCELLED' THEN 1 ELSE 0 END),0) AS cancelled_count FROM request_record WHERE received_at >= $1 AND received_at < $2", from_ms, to_ms).await
    }

    pub async fn stat_from_metrics(
        database: &DatabaseRuntime,
        from_bucket_ms: i64,
        to_bucket_ms: i64,
    ) -> Result<RequestStatV2, PersistenceError> {
        load_stat(database, "SELECT CAST(COALESCE(SUM(request_count),0) AS BIGINT) AS request_count,CAST(COALESCE(SUM(success_count),0) AS BIGINT) AS success_count,CAST(COALESCE(SUM(error_count),0) AS BIGINT) AS error_count,CAST(COALESCE(SUM(cancelled_count),0) AS BIGINT) AS cancelled_count FROM metric_request_rollup_minute WHERE scope_type='GLOBAL' AND scope_id='all' AND bucket_start_ms >= $1 AND bucket_start_ms < $2", from_bucket_ms, to_bucket_ms).await
    }
}

async fn load_quota_rows(
    database: &DatabaseRuntime,
    api_key_id: Option<i64>,
    day_start: i64,
    month_start: i64,
    timestamp_ms: i64,
) -> Result<Vec<ApiKeyQuotaRollup>, PersistenceError> {
    let day_end = ApiKeyQuotaWindowKind::Day
        .next_window_start(timestamp_ms)
        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
    let month_end = ApiKeyQuotaWindowKind::Month
        .next_window_start(timestamp_ms)
        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
    let mut values = Vec::new();
    for (kind, start, end) in [
        (ApiKeyQuotaWindowKind::Day, day_start, day_end),
        (ApiKeyQuotaWindowKind::Month, month_start, month_end),
    ] {
        let rows = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                const SELECT: &str = "SELECT r.api_key_id,COUNT(*) AS request_count,CAST(COALESCE(SUM(u.known_token_lower_bound),0) AS BIGINT) AS known_token_lower_bound,COALESCE(SUM(CASE WHEN u.applicability='APPLICABLE' AND (u.completeness<>'COMPLETE' OR u.finality<>'FINAL') THEN 1 ELSE 0 END),0) AS token_usage_gap_count FROM request_record r JOIN request_usage_fact u ON u.request_record_id=r.record_id";
                if let Some(api_key_id) = api_key_id {
                    diesel_async::RunQueryDsl::load::<QuotaRow>(
                        diesel::sql_query(format!("{SELECT} WHERE r.api_key_id=$1 AND r.received_at+r.total_duration_ms >= $2 AND r.received_at+r.total_duration_ms < $3 GROUP BY r.api_key_id ORDER BY r.api_key_id"))
                            .bind::<BigInt,_>(api_key_id)
                            .bind::<BigInt,_>(start)
                            .bind::<BigInt,_>(end),
                        &mut **conn,
                    ).await.map_err(PersistenceError::from)
                } else {
                    diesel_async::RunQueryDsl::load::<QuotaRow>(
                        diesel::sql_query(format!("{SELECT} WHERE r.received_at+r.total_duration_ms >= $1 AND r.received_at+r.total_duration_ms < $2 GROUP BY r.api_key_id ORDER BY r.api_key_id"))
                            .bind::<BigInt,_>(start)
                            .bind::<BigInt,_>(end),
                        &mut **conn,
                    ).await.map_err(PersistenceError::from)
                }
            })
        })).await?;
        for row in rows {
            values.push(
                ApiKeyQuotaRollup::try_new(
                    row.api_key_id,
                    kind,
                    start,
                    row.request_count,
                    row.known_token_lower_bound,
                    row.token_usage_gap_count,
                )
                .map_err(|error| PersistenceError::InternalServerError(Some(error.to_string())))?,
            );
        }
    }
    values.sort_by_key(|value| (value.api_key_id, value.window_kind));
    Ok(values)
}

fn map_request_summary(row: RequestSummaryRow) -> RequestSummaryV2 {
    RequestSummaryV2 {
        record_id: row.record_id,
        request_id: row.request_id,
        api_key_id: row.api_key_id,
        api_key_name: row.api_key_name,
        operation: row.operation,
        status: row.status,
        terminal_stage: row.terminal_stage,
        visibility: row.visibility,
        error_code: row.error_code,
        requested_model_name: row.requested_model_name,
        logical_model_name: row.logical_model_name,
        physical_model_name: row.physical_model_name,
        upstream_model_name: row.upstream_model_name,
        received_at: row.received_at,
        total_duration_ms: row.total_duration_ms,
        first_response_body_after_ms: row.first_response_body_after_ms,
        first_token_after_ms: row.first_token_after_ms,
        request_count: row.request_count,
        usage_completeness: row.usage_completeness,
        usage_finality: row.usage_finality,
        known_input_tokens: row.known_input_tokens,
        known_cache_read_input_tokens: row.known_cache_read_input_tokens,
        known_output_tokens: row.known_output_tokens,
        known_input_images: row.known_input_images,
        known_output_images: row.known_output_images,
        known_token_lower_bound: row.known_token_lower_bound,
        unknown_usage_count: row.unknown_usage_count,
        settlement_status: row.settlement_status,
        diagnostic: row
            .diagnostic_source
            .map(|source| RequestDiagnosticOriginV2 {
                source,
                entry_kind: row
                    .diagnostic_entry_kind
                    .expect("diagnostic context entry kind is required"),
                case_id: row
                    .diagnostic_case_id
                    .expect("diagnostic context case id is required"),
                template_version: row
                    .diagnostic_template_version
                    .expect("diagnostic context template version is required"),
                step_ordinal: row
                    .diagnostic_step_ordinal
                    .expect("diagnostic context step ordinal is required"),
                channel_type: row
                    .diagnostic_channel_type
                    .expect("diagnostic context channel type is required"),
                api_id: row
                    .diagnostic_api_id
                    .expect("diagnostic context API id is required"),
            }),
        cost: RequestCostSummaryV2 {
            rating_status: row.rating_status,
            component_count: row.component_count,
            unknown_component_count: row.unknown_component_count,
            single_source_currency: row.single_source_currency,
            known_source_amount_picos_exact: row
                .known_source_amount_picos
                .map(|amount| amount.to_string()),
            usd_amount_picos_exact: row.usd_amount_picos.map(|amount| amount.to_string()),
            known_source_amount_picos: row.known_source_amount_picos,
            usd_amount_picos: row.usd_amount_picos,
        },
    }
}

async fn load_stat(
    database: &DatabaseRuntime,
    sql: &'static str,
    from_ms: i64,
    to_ms: i64,
) -> Result<RequestStatV2, PersistenceError> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let row = diesel_async::RunQueryDsl::get_result::<StatRow>(
                        diesel::sql_query(sql)
                            .bind::<BigInt, _>(from_ms)
                            .bind::<BigInt, _>(to_ms),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    Ok(RequestStatV2 {
                        request_count: row.request_count,
                        success_count: row.success_count,
                        error_count: row.error_count,
                        cancelled_count: row.cancelled_count,
                    })
                })
            })
        })
        .await
}

async fn load_dashboard_period_top_counts(
    database: &DatabaseRuntime,
    sql: &'static str,
    from_ms: i64,
    to_ms: i64,
    provider_id: Option<i64>,
    api_key_id: Option<i64>,
) -> Result<Vec<DashboardPeriodTopCountV2>, PersistenceError> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let rows = diesel_async::RunQueryDsl::load::<DashboardPeriodTopCountRow>(
                        diesel::sql_query(sql)
                            .bind::<BigInt, _>(from_ms)
                            .bind::<BigInt, _>(to_ms)
                            .bind::<Nullable<BigInt>, _>(provider_id)
                            .bind::<Nullable<BigInt>, _>(api_key_id),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    Ok(rows
                        .into_iter()
                        .map(|row| DashboardPeriodTopCountV2 {
                            provider_id: row.provider_id,
                            provider_name: row.provider_name,
                            model_id: row.model_id,
                            model_name: row.model_name,
                            value: row.value,
                            request_count: row.request_count,
                        })
                        .collect())
                })
            })
        })
        .await
}

pub fn source_currency_totals(components: &[RequestCostComponentV2]) -> BTreeMap<String, i64> {
    let mut totals = BTreeMap::new();
    for component in components {
        if let (Some(currency), Some(amount)) = (
            component.source_currency_code.as_ref(),
            component.source_amount_picos,
        ) {
            *totals.entry(currency.clone()).or_insert(0) += amount;
        }
    }
    totals
}
