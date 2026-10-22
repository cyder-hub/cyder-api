//! Ordinary columns only. Lists never decode detail_json or billing_json.
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};
use serde::{Serialize, Serializer};

fn exact<S: Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}
fn exact_optional<S: Serializer>(value: &Option<i64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serializer.serialize_some(&value.to_string()),
        None => serializer.serialize_none(),
    }
}
#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestRootV22 {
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
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestDataSummaryV22 {
    #[diesel(sql_type = BigInt)]
    pub record_format_version: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub upstream_request_sent_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub first_response_body_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub first_token_after_ms: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub usage_status: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_token_lower_bound: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_input_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_cache_read_input_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_output_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_input_images: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub known_output_images: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub primary_output_tokens: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub pricing_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub wallet_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub pricing_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub cost_amount_picos: Option<i64>,
    #[diesel(sql_type = BigInt)]
    #[serde(serialize_with = "exact")]
    pub wallet_amount_picos: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub pricing_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub cost_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub wallet_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Text)]
    pub pricing_status: String,
    #[diesel(sql_type = Text)]
    pub cost_status: String,
    #[diesel(sql_type = Text)]
    pub wallet_settlement_status: String,
    #[diesel(sql_type = Bool)]
    pub has_pricing_adjustment: bool,
    #[diesel(sql_type = BigInt)]
    pub primary_pricing_issue_flags: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestToolSummaryV22 {
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub tool_model_version_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub tool_pricing_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub tool_cost_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub tool_wallet_usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub primary_pricing_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub tool_pricing_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub primary_cost_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub tool_cost_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub primary_wallet_settlement_status: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub tool_wallet_settlement_status: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub tool_pricing_issue_flags: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestDisplayV22 {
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
    #[diesel(sql_type = Nullable<BigInt>)]
    #[serde(serialize_with = "exact_optional")]
    pub tool_model_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub tool_model_name: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub tool_upstream_model_name: Option<String>,
    #[diesel(sql_type = Text)]
    pub request_source: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub diagnostic_entry_kind: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub diagnostic_case_id: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub diagnostic_template_version: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub diagnostic_step_ordinal: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub struct RequestSummaryV22 {
    #[diesel(embed)]
    #[serde(flatten)]
    pub record: RequestRootV22,
    #[diesel(embed)]
    #[serde(flatten)]
    pub data: RequestDataSummaryV22,
    #[diesel(embed)]
    #[serde(flatten)]
    pub tool: RequestToolSummaryV22,
    #[diesel(embed)]
    #[serde(flatten)]
    pub display: RequestDisplayV22,
    #[diesel(embed)]
    #[serde(skip)]
    pub(crate) integrity: RequestIntegrityV22,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub(crate) struct RequestIntegrityV22 {
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_user_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub account_currency: Option<String>,
}

pub(super) const COLUMNS: &str = "r.record_id,r.request_id,r.client_request_id,r.user_id,r.api_key_id,r.api_key_credential_id,r.logical_model_id,r.logical_model_version_id,r.model_id,r.model_version_id,r.provider_id,r.provider_version_id,r.provider_credential_id,r.api_id,r.requested_model_name,r.resolved_patch_suffix,r.upstream_reported_model,r.operation,r.downstream_protocol,r.status,r.visibility,r.error_code,r.upstream_outcome,r.actual_response_mode,r.upstream_http_status,r.received_at,r.persisted_at,r.total_duration_ms,d.record_format_version,d.upstream_request_sent_after_ms,d.first_response_body_after_ms,d.first_token_after_ms,d.usage_status,d.known_token_lower_bound,d.known_input_tokens,d.known_cache_read_input_tokens,d.known_output_tokens,d.known_input_images,d.known_output_images,d.primary_output_tokens,d.pricing_currency_code,d.wallet_currency_code,d.pricing_amount_picos,d.cost_amount_picos,d.wallet_amount_picos,d.pricing_usd_amount_picos,d.cost_usd_amount_picos,d.wallet_usd_amount_picos,d.pricing_status,d.cost_status,d.wallet_settlement_status,d.has_pricing_adjustment,d.primary_pricing_issue_flags,t.tool_model_version_id,t.tool_pricing_usd_amount_picos,t.tool_cost_usd_amount_picos,t.tool_wallet_usd_amount_picos,t.primary_pricing_status,t.tool_pricing_status,t.primary_cost_status,t.tool_cost_status,t.primary_wallet_settlement_status,t.tool_wallet_settlement_status,t.tool_pricing_issue_flags,u.nickname AS user_name,k.name AS api_key_name,kc.key_mask AS api_key_mask,p.name AS provider_name,pc.key_mask AS provider_credential_mask,mv.public_name AS physical_model_name,mv.upstream_model_name AS upstream_model_name,lv.public_name AS logical_model_name,pv.channel_type AS channel_type,tmv.model_id AS tool_model_id,tmv.public_name AS tool_model_name,tmv.upstream_model_name AS tool_upstream_model_name,COALESCE(dc.source,'STANDARD') AS request_source,dc.entry_kind AS diagnostic_entry_kind,dc.case_id AS diagnostic_case_id,dc.template_version AS diagnostic_template_version,dc.step_ordinal AS diagnostic_step_ordinal,ct.amount_picos AS debit_amount_picos,ct.user_id AS debit_user_id,ca.currency_code AS account_currency";
