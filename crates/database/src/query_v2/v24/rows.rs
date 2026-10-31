//! Native V24 ordinary-column projections. Tool rows are separate from parent pagination.
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Integer, Nullable, Text},
};
use serde::{Serialize, Serializer};
pub(super) fn exact<S: Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}
fn exact_optional<S: Serializer>(value: &Option<i64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_some(&value.to_string()),
        None => serializer.serialize_none(),
    }
}
#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestRootV24 {
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub record_id: i64,
    #[diesel(sql_type = Text)]
    pub request_id: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub client_request_id: Option<String>,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub user_id: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub api_key_id: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub api_key_credential_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub logical_model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub logical_model_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub model_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub provider_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub provider_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub provider_credential_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub api_id: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub requested_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub resolved_patch_suffix: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub upstream_reported_model: Option<String>,
    #[diesel(sql_type = Text)]
    pub operation: String,
    #[diesel(sql_type = Text)]
    pub downstream_protocol: String,
    #[diesel(sql_type = Text)]
    pub status: String,
    #[diesel(sql_type = Text)]
    pub visibility: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub error_code: Option<String>,
    #[diesel(sql_type = Text)]
    pub upstream_outcome: String,
    #[diesel(sql_type = Text)]
    pub actual_response_mode: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub upstream_http_status: Option<i64>,
    #[diesel(sql_type = BigInt)]
    pub received_at: i64,
    #[diesel(sql_type = BigInt)]
    pub persisted_at: i64,
    #[diesel(sql_type = BigInt)]
    pub total_duration_ms: i64,
    #[diesel(sql_type = Text)]
    pub request_source: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub upstream_request_sent_after_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestDataSummaryV24 {
    #[diesel(sql_type = BigInt)]
    pub record_format_version: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub first_response_body_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub first_token_after_ms: Option<i64>,
    #[diesel(sql_type = Integer)]
    pub primary_usage_flags: i32,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_token_lower_bound: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_output_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_uncached_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_cache_read_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_cache_write_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_input_images: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_output_images: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub primary_pricing_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub wallet_currency_code: Option<String>,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_wallet_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub primary_usd_amount_picos: i64,
    #[diesel(sql_type = Text)]
    pub primary_pricing_status: String,
    #[diesel(sql_type = Text)]
    pub primary_cost_status: String,
    #[diesel(sql_type = Text)]
    pub primary_wallet_settlement_status: String,
    #[diesel(sql_type = Integer)]
    pub accounting_flags: i32,
    #[diesel(sql_type = Integer)]
    pub pricing_flags: i32,
    #[diesel(sql_type = Text)]
    pub request_transform_status: String,
    #[diesel(sql_type = Text)]
    pub response_transform_status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestToolSummaryV24 {
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub request_record_id: i64,
    #[diesel(sql_type = Integer)]
    pub tool_ordinal: i32,
    #[diesel(sql_type = Text)]
    pub tool_kind: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub model_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub upstream_reported_model: Option<String>,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub call_count: i64,
    #[diesel(sql_type = Integer)]
    pub usage_flags: i32,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub token_lower_bound: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub output_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub uncached_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub cache_read_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub cache_write_input_tokens: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub input_images: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub output_images: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub pricing_currency_code: Option<String>,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub wallet_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub usd_amount_picos: i64,
    #[diesel(sql_type = Text)]
    pub pricing_status: String,
    #[diesel(sql_type = Text)]
    pub cost_status: String,
    #[diesel(sql_type = Text)]
    pub wallet_settlement_status: String,
    #[diesel(sql_type = Integer)]
    pub accounting_flags: i32,
    #[diesel(sql_type = Integer)]
    pub pricing_flags: i32,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub model_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub provider_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub upstream_model_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestDisplayV24 {
    #[diesel(sql_type = Text)]
    pub user_name: String,
    #[diesel(sql_type = Text)]
    pub api_key_name: String,
    #[diesel(sql_type = Text)]
    pub api_key_mask: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider_credential_mask: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub physical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub upstream_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub logical_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub channel_type: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub(crate) struct RequestIntegrityV24 {
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_user_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub account_currency: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub(crate) struct RequestRowV24 {
    #[diesel(embed)]
    pub record: RequestRootV24,
    #[diesel(embed)]
    pub data: RequestDataSummaryV24,
    #[diesel(embed)]
    pub display: RequestDisplayV24,
    #[diesel(embed)]
    pub integrity: RequestIntegrityV24,
}
pub(crate) const COLUMNS: &str = "r.record_id,r.request_id,r.client_request_id,r.user_id,r.api_key_id,r.api_key_credential_id,r.logical_model_id,r.logical_model_version_id,r.model_id,r.model_version_id,r.provider_id,r.provider_version_id,r.provider_credential_id,r.api_id,r.requested_model_name,r.resolved_patch_suffix,r.upstream_reported_model,r.operation,r.downstream_protocol,r.status,r.visibility,r.error_code,r.upstream_outcome,r.actual_response_mode,r.upstream_http_status,r.received_at,r.persisted_at,r.total_duration_ms,r.request_source,r.upstream_request_sent_after_ms,d.record_format_version,d.first_response_body_after_ms,d.first_token_after_ms,d.primary_usage_flags,d.primary_token_lower_bound,d.primary_input_tokens,d.primary_output_tokens,d.primary_uncached_input_tokens,d.primary_cache_read_input_tokens,d.primary_cache_write_input_tokens,d.primary_input_images,d.primary_output_images,d.primary_pricing_currency_code,d.wallet_currency_code,d.primary_amount_picos,d.primary_wallet_amount_picos,d.primary_usd_amount_picos,d.primary_pricing_status,d.primary_cost_status,d.primary_wallet_settlement_status,d.accounting_flags,d.pricing_flags,d.request_transform_status,d.response_transform_status,u.nickname AS user_name,k.name AS api_key_name,kc.key_mask AS api_key_mask,p.name AS provider_name,pc.key_mask AS provider_credential_mask,mv.public_name AS physical_model_name,mv.upstream_model_name AS upstream_model_name,lv.public_name AS logical_model_name,pv.channel_type AS channel_type,ct.amount_picos AS debit_amount_picos,ct.user_id AS debit_user_id,ca.currency_code AS account_currency";
pub(crate) const DATA_FIELDS: &[&str] = &[
    "record_format_version",
    "first_response_body_after_ms",
    "first_token_after_ms",
    "primary_usage_flags",
    "primary_token_lower_bound",
    "primary_input_tokens",
    "primary_output_tokens",
    "primary_uncached_input_tokens",
    "primary_cache_read_input_tokens",
    "primary_cache_write_input_tokens",
    "primary_input_images",
    "primary_output_images",
    "primary_pricing_currency_code",
    "wallet_currency_code",
    "primary_amount_picos",
    "primary_wallet_amount_picos",
    "primary_usd_amount_picos",
    "primary_pricing_status",
    "primary_cost_status",
    "primary_wallet_settlement_status",
    "accounting_flags",
    "pricing_flags",
    "request_transform_status",
    "response_transform_status",
];
pub(crate) const TOOL_FIELDS: &[&str] = &[
    "request_record_id",
    "tool_ordinal",
    "tool_kind",
    "model_version_id",
    "upstream_reported_model",
    "call_count",
    "usage_flags",
    "token_lower_bound",
    "input_tokens",
    "output_tokens",
    "uncached_input_tokens",
    "cache_read_input_tokens",
    "cache_write_input_tokens",
    "input_images",
    "output_images",
    "pricing_currency_code",
    "amount_picos",
    "wallet_amount_picos",
    "usd_amount_picos",
    "pricing_status",
    "cost_status",
    "wallet_settlement_status",
    "accounting_flags",
    "pricing_flags",
];
pub(crate) const TOOL_COLUMNS: &str = "t.request_record_id,t.tool_ordinal,t.tool_kind,t.model_version_id,t.upstream_reported_model,t.call_count,t.usage_flags,t.token_lower_bound,t.input_tokens,t.output_tokens,t.uncached_input_tokens,t.cache_read_input_tokens,t.cache_write_input_tokens,t.input_images,t.output_images,t.pricing_currency_code,t.amount_picos,t.wallet_amount_picos,t.usd_amount_picos,t.pricing_status,t.cost_status,t.wallet_settlement_status,t.accounting_flags,t.pricing_flags,mv.model_id AS model_id,COALESCE(mv.provider_id,r.provider_id) AS provider_id,mv.public_name AS model_name,p.name AS provider_name,mv.upstream_model_name AS upstream_model_name";
