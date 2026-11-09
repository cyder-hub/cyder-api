//! New-install ordinary row mappings; no defaults, conversions or compatibility reads.
use diesel::prelude::*;

macro_rules! current_rows {
    ($backend:ident) => {
        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = request_record)]
        #[diesel(primary_key(record_id))]
        pub struct RequestRecordRow {
            pub record_id: i64,
            pub request_id: String,
            pub client_request_id: Option<String>,
            pub user_id: i64,
            pub api_key_id: i64,
            pub api_key_credential_id: i64,
            pub logical_model_id: Option<i64>,
            pub logical_model_version_id: Option<i64>,
            pub model_id: Option<i64>,
            pub model_version_id: Option<i64>,
            pub provider_id: Option<i64>,
            pub provider_version_id: Option<i64>,
            pub provider_credential_id: Option<i64>,
            pub api_id: Option<String>,
            pub requested_model_name: Option<String>,
            pub resolved_patch_suffix: Option<String>,
            pub upstream_reported_model: Option<String>,
            pub operation: String,
            pub downstream_protocol: String,
            pub status: String,
            pub visibility: String,
            pub error_code: Option<String>,
            pub upstream_outcome: String,
            pub actual_response_mode: String,
            pub upstream_http_status: Option<i64>,
            pub received_at: i64,
            pub persisted_at: i64,
            pub total_duration_ms: i64,
            pub request_source: String,
            pub upstream_request_sent_after_ms: Option<i64>,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = request_record_data)]
        #[diesel(primary_key(request_record_id))]
        pub struct RequestRecordDataRow {
            pub request_record_id: i64,
            pub first_response_body_after_ms: Option<i64>,
            pub first_token_after_ms: Option<i64>,
            pub primary_usage_flags: i32,
            pub primary_token_lower_bound: i64,
            pub primary_input_tokens: i64,
            pub primary_output_tokens: i64,
            pub primary_uncached_input_tokens: i64,
            pub primary_cache_read_input_tokens: i64,
            pub primary_cache_write_input_tokens: i64,
            pub primary_input_images: i64,
            pub primary_output_images: i64,
            pub primary_pricing_currency_code: Option<String>,
            pub wallet_currency_code: Option<String>,
            pub primary_amount_picos: i64,
            pub primary_wallet_amount_picos: i64,
            pub primary_usd_amount_picos: i64,
            pub primary_pricing_status: String,
            pub primary_cost_status: String,
            pub primary_wallet_settlement_status: String,
            pub accounting_flags: i32,
            pub pricing_flags: i32,
            pub rate_card_version_id: Option<i64>,
            pub pricing_adjustment_id: Option<i64>,
            pub request_transform_status: String,
            pub response_transform_status: String,
            pub detail_json: String,
            pub billing_json: String,
            pub diagnostic_json: Option<String>,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name=operation_audit)]
        pub struct OperationAuditRow {
            pub id: i64,
            pub occurred_at: i64,
            pub actor_user_id: i64,
            pub operation_kind: String,
            pub result: String,
            pub target_kind: String,
            pub target_id: Option<i64>,
            pub detail_json: String,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = request_record_tool)]
        #[diesel(primary_key(request_record_id, tool_ordinal))]
        pub struct RequestRecordToolRow {
            pub request_record_id: i64,
            pub tool_ordinal: i32,
            pub tool_kind: String,
            pub model_version_id: Option<i64>,
            pub upstream_reported_model: Option<String>,
            pub call_count: i64,
            pub usage_flags: i32,
            pub token_lower_bound: i64,
            pub input_tokens: i64,
            pub output_tokens: i64,
            pub uncached_input_tokens: i64,
            pub cache_read_input_tokens: i64,
            pub cache_write_input_tokens: i64,
            pub input_images: i64,
            pub output_images: i64,
            pub pricing_currency_code: Option<String>,
            pub amount_picos: i64,
            pub wallet_amount_picos: i64,
            pub usd_amount_picos: i64,
            pub pricing_status: String,
            pub cost_status: String,
            pub wallet_settlement_status: String,
            pub accounting_flags: i32,
            pub pricing_flags: i32,
            pub rate_card_version_id: Option<i64>,
            pub pricing_adjustment_id: Option<i64>,
            pub detail_json: String,
            pub billing_json: String,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = request_artifact)]
        #[diesel(primary_key(request_record_id, artifact_kind))]
        pub struct RequestArtifactRow {
            pub request_record_id: i64,
            pub artifact_kind: String,
            pub storage_backend: Option<String>,
            pub object_state: String,
            pub object_state_updated_at: i64,
            pub captured_at: i64,
            pub partial_reason: Option<String>,
            pub failure_code: Option<String>,
            pub content_type: String,
            pub content_encoding: String,
            pub original_size_bytes: Option<i64>,
            pub stored_size_bytes: Option<i64>,
            pub content_sha256: Option<String>,
            pub object_sha256: Option<String>,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = fx_rate_fact)]
        #[diesel(primary_key(id))]
        pub struct FxRateFactRow {
            pub id: i64,
            pub quote_currency: String,
            pub rate_numerator: i64,
            pub rate_denominator: i64,
            pub source: String,
            pub provider_date: Option<String>,
            pub manual_reason: Option<String>,
            pub effective_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_account)]
        #[diesel(primary_key(user_id))]
        pub struct CreditAccountRow {
            pub user_id: i64,
            pub currency_code: String,
            pub available_amount_picos: i64,
            pub consumed_amount_picos: i64,
            pub revision: i64,
            pub updated_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_transaction)]
        #[diesel(primary_key(id))]
        pub struct CreditTransactionRow {
            pub id: i64,
            pub user_id: i64,
            pub kind: String,
            pub amount_picos: i64,
            pub adjustment_operation_id: Option<String>,
            pub request_record_id: Option<i64>,
            pub replenishment_cycle_id: Option<i64>,
            pub created_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_adjustment_receipt)]
        #[diesel(primary_key(operation_id))]
        pub struct CreditAdjustmentReceiptRow {
            pub operation_id: String,
            pub user_id: i64,
            pub operation: String,
            pub requested_amount_picos: i64,
            pub resulting_available_amount_picos: i64,
            pub balance_revision: i64,
            pub reason: String,
            pub created_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_replenishment_plan)]
        #[diesel(primary_key(user_id))]
        pub struct CreditReplenishmentPlanRow {
            pub user_id: i64,
            pub current_version_id: i64,
            pub revision: i64,
            pub enabled: bool,
            pub last_processed_cycle_key: Option<String>,
            pub next_scheduled_at: Option<i64>,
            pub created_at: i64,
            pub updated_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_replenishment_plan_version)]
        #[diesel(primary_key(id))]
        pub struct CreditReplenishmentPlanVersionRow {
            pub id: i64,
            pub user_id: i64,
            pub mode: String,
            pub amount_picos: i64,
            pub cap_amount_picos: Option<i64>,
            pub interval_kind: String,
            pub timezone: String,
            pub created_at: i64,
        }

        #[derive(
            Queryable,
            QueryableByName,
            Selectable,
            Insertable,
            Identifiable,
            Debug,
            Clone,
            PartialEq,
            Eq,
        )]
        #[diesel(table_name = credit_replenishment_cycle)]
        #[diesel(primary_key(id))]
        pub struct CreditReplenishmentCycleRow {
            pub id: i64,
            pub user_id: i64,
            pub plan_version_id: i64,
            pub local_cycle_key: String,
            pub balance_before_picos: i64,
            pub execution_reason: String,
            pub executed_at: i64,
        }
    };
}

pub mod postgres {
    use super::*;
    use crate::schema::postgres::*;
    current_rows!(postgres);
}

pub mod sqlite {
    use super::*;
    use crate::schema::sqlite::*;
    current_rows!(sqlite);
}
