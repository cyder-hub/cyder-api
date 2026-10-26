//! Statistics do not transport request IDs, model-name inputs or credential masks.
//! Historical association checks and actual wallet-ledger checks remain shared.
use crate::{error::PersistenceError, query_v2::v22::*};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Nullable, Text},
};

#[derive(QueryableByName)]
pub(in crate::statistics::facts) struct Root {
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub logical_model_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub model_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub provider_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub api_id: Option<String>,
    #[diesel(sql_type=Text)]
    pub operation: String,
    #[diesel(sql_type=Text)]
    pub downstream_protocol: String,
    #[diesel(sql_type=Text)]
    pub status: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub error_code: Option<String>,
    #[diesel(sql_type=Text)]
    pub upstream_outcome: String,
    #[diesel(sql_type=Text)]
    pub actual_response_mode: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub upstream_http_status: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub received_at: i64,
    #[diesel(sql_type=BigInt)]
    pub total_duration_ms: i64,
    #[diesel(sql_type=Text)]
    pub request_source: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub upstream_request_sent_after_ms: Option<i64>,
}

#[derive(QueryableByName)]
pub(in crate::statistics::facts) struct Display {
    #[diesel(sql_type=Text)]
    pub user_name: String,
    #[diesel(sql_type=Text)]
    pub api_key_name: String,
    #[diesel(sql_type=Nullable<Text>)]
    pub provider_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub physical_model_name: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    pub logical_model_name: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub tool_model_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    pub tool_model_name: Option<String>,
}

#[derive(QueryableByName)]
pub(in crate::statistics::facts) struct Summary {
    #[diesel(embed)]
    pub record: Root,
    #[diesel(embed)]
    pub data: RequestDataSummaryV22,
    #[diesel(embed)]
    pub tool: RequestToolSummaryV22,
    #[diesel(embed)]
    pub display: Display,
    #[diesel(embed)]
    pub integrity: RequestIntegrityV22,
    #[diesel(sql_type=Bool)]
    history_complete: bool,
}

impl Summary {
    pub(super) fn validate(&self) -> Result<(), PersistenceError> {
        super::v22::check_summary_parts(
            &self.data,
            &self.tool,
            &self.integrity,
            self.record.user_id,
            &self.record.request_source,
            !self.history_complete,
            self.display.tool_model_id.is_some(),
        )
    }
}

pub(super) const COLUMNS: &str = "r.record_id,r.user_id,r.api_key_id,r.logical_model_id,r.model_id,r.provider_id,r.api_id,r.operation,r.downstream_protocol,r.status,r.error_code,r.upstream_outcome,r.actual_response_mode,r.upstream_http_status,r.received_at,r.total_duration_ms,r.request_source,r.upstream_request_sent_after_ms,d.record_format_version,d.first_response_body_after_ms,d.first_token_after_ms,d.usage_status,d.known_token_lower_bound,d.known_input_tokens,d.known_cache_read_input_tokens,d.known_output_tokens,d.known_input_images,d.known_output_images,d.primary_output_tokens,d.pricing_currency_code,d.wallet_currency_code,d.pricing_amount_picos,d.cost_amount_picos,d.wallet_amount_picos,d.pricing_usd_amount_picos,d.cost_usd_amount_picos,d.wallet_usd_amount_picos,d.pricing_status,d.cost_status,d.wallet_settlement_status,d.has_pricing_adjustment,d.primary_pricing_issue_flags,d.request_transform_status,d.response_transform_status,t.tool_model_version_id,t.tool_pricing_usd_amount_picos,t.tool_cost_usd_amount_picos,t.tool_wallet_usd_amount_picos,t.primary_pricing_status,t.tool_pricing_status,t.primary_cost_status,t.tool_cost_status,t.primary_wallet_settlement_status,t.tool_wallet_settlement_status,t.tool_pricing_issue_flags,u.nickname AS user_name,k.name AS api_key_name,p.name AS provider_name,mv.public_name AS physical_model_name,lv.public_name AS logical_model_name,tmv.model_id AS tool_model_id,tmv.public_name AS tool_model_name,ct.amount_picos AS debit_amount_picos,ct.user_id AS debit_user_id,ca.currency_code AS account_currency,((r.model_version_id IS NULL OR mv.public_name IS NOT NULL) AND (r.logical_model_version_id IS NULL OR lv.public_name IS NOT NULL) AND (r.provider_version_id IS NULL OR pv.channel_type IS NOT NULL) AND (r.provider_credential_id IS NULL OR pc.key_mask IS NOT NULL) AND kc.key_mask IS NOT NULL) AS history_complete";
