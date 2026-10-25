//! Borrowed shared facts keep V22 and V23 validation and financial invariants identical.
use super::{v22::*, v23::TerminalRecordInputV23};
use crate::{channel::ChannelApiId, enums::*};

pub(crate) struct TerminalCore<'a> {
    pub record: CoreRecord<'a>,
    pub data: CoreData<'a>,
    pub tool: Option<&'a RequestRecordToolV22>,
    pub artifacts: &'a Vec<RequestArtifactV22>,
}

pub(crate) struct CoreRecord<'a> {
    pub record_id: FactIdV22,
    pub request_id: &'a super::RequestRecordId,
    pub client_request_id: &'a Option<String>,
    pub logical_model_id: Option<FactIdV22>,
    pub logical_model_version_id: Option<FactIdV22>,
    pub model_id: Option<FactIdV22>,
    pub model_version_id: Option<FactIdV22>,
    pub provider_id: Option<FactIdV22>,
    pub provider_version_id: Option<FactIdV22>,
    pub provider_credential_id: Option<FactIdV22>,
    pub api_id: Option<ChannelApiId>,
    pub requested_model_name: &'a Option<String>,
    pub resolved_patch_suffix: &'a Option<String>,
    pub upstream_reported_model: &'a Option<String>,
    pub operation: RequestOperation,
    pub status: RequestRecordStatus,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub upstream_http_status: Option<u16>,
    pub received_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
}

pub(crate) struct CoreData<'a> {
    pub request_record_id: FactIdV22,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub usage_status: Option<UsageStatusV22>,
    pub known_token_lower_bound: Option<NonnegativeV22>,
    pub known_input_tokens: Option<NonnegativeV22>,
    pub known_cache_read_input_tokens: Option<NonnegativeV22>,
    pub known_output_tokens: Option<NonnegativeV22>,
    pub known_input_images: Option<NonnegativeV22>,
    pub known_output_images: Option<NonnegativeV22>,
    pub primary_output_tokens: Option<NonnegativeV22>,
    pub pricing_currency_code: Option<MoneyCurrencyV22>,
    pub wallet_currency_code: Option<MoneyCurrencyV22>,
    pub pricing_amount_picos: Option<NonnegativeV22>,
    pub cost_amount_picos: Option<NonnegativeV22>,
    pub wallet_amount_picos: NonnegativeV22,
    pub pricing_usd_amount_picos: Option<NonnegativeV22>,
    pub cost_usd_amount_picos: Option<NonnegativeV22>,
    pub wallet_usd_amount_picos: Option<NonnegativeV22>,
    pub pricing_status: PricingStatusV22,
    pub cost_status: PricingStatusV22,
    pub wallet_settlement_status: WalletSettlementStatusV22,
    pub has_pricing_adjustment: bool,
    pub primary_pricing_issue_flags: u8,
    pub detail_json: &'a DetailV22,
    pub billing_json: &'a BillingV22,
}

impl<'a> From<&'a TerminalRecordInputV22> for TerminalCore<'a> {
    fn from(input: &'a TerminalRecordInputV22) -> Self {
        let r = &input.record;
        let d = &input.data;
        Self {
            record: CoreRecord {
                record_id: r.record_id,
                request_id: &r.request_id,
                client_request_id: &r.client_request_id,
                logical_model_id: r.logical_model_id,
                logical_model_version_id: r.logical_model_version_id,
                model_id: r.model_id,
                model_version_id: r.model_version_id,
                provider_id: r.provider_id,
                provider_version_id: r.provider_version_id,
                provider_credential_id: r.provider_credential_id,
                api_id: r.api_id,
                requested_model_name: &r.requested_model_name,
                resolved_patch_suffix: &r.resolved_patch_suffix,
                upstream_reported_model: &r.upstream_reported_model,
                operation: r.operation,
                status: r.status,
                upstream_outcome: r.upstream_outcome,
                actual_response_mode: r.actual_response_mode,
                upstream_http_status: r.upstream_http_status,
                received_at: r.received_at,
                persisted_at: r.persisted_at,
                total_duration_ms: r.total_duration_ms,
            },
            data: CoreData {
                request_record_id: d.request_record_id,
                upstream_request_sent_after_ms: d.upstream_request_sent_after_ms,
                first_response_body_after_ms: d.first_response_body_after_ms,
                first_token_after_ms: d.first_token_after_ms,
                usage_status: d.usage_status,
                known_token_lower_bound: d.known_token_lower_bound,
                known_input_tokens: d.known_input_tokens,
                known_cache_read_input_tokens: d.known_cache_read_input_tokens,
                known_output_tokens: d.known_output_tokens,
                known_input_images: d.known_input_images,
                known_output_images: d.known_output_images,
                primary_output_tokens: d.primary_output_tokens,
                pricing_currency_code: d.pricing_currency_code,
                wallet_currency_code: d.wallet_currency_code,
                pricing_amount_picos: d.pricing_amount_picos,
                cost_amount_picos: d.cost_amount_picos,
                wallet_amount_picos: d.wallet_amount_picos,
                pricing_usd_amount_picos: d.pricing_usd_amount_picos,
                cost_usd_amount_picos: d.cost_usd_amount_picos,
                wallet_usd_amount_picos: d.wallet_usd_amount_picos,
                pricing_status: d.pricing_status,
                cost_status: d.cost_status,
                wallet_settlement_status: d.wallet_settlement_status,
                has_pricing_adjustment: d.has_pricing_adjustment,
                primary_pricing_issue_flags: d.primary_pricing_issue_flags,
                detail_json: &d.detail_json,
                billing_json: &d.billing_json,
            },
            tool: input.tool.as_ref(),
            artifacts: &input.artifacts,
        }
    }
}

impl<'a> From<&'a TerminalRecordInputV23> for TerminalCore<'a> {
    fn from(input: &'a TerminalRecordInputV23) -> Self {
        let r = &input.record;
        let d = &input.data;
        Self {
            record: CoreRecord {
                record_id: r.record_id,
                request_id: &r.request_id,
                client_request_id: &r.client_request_id,
                logical_model_id: r.logical_model_id,
                logical_model_version_id: r.logical_model_version_id,
                model_id: r.model_id,
                model_version_id: r.model_version_id,
                provider_id: r.provider_id,
                provider_version_id: r.provider_version_id,
                provider_credential_id: r.provider_credential_id,
                api_id: r.api_id,
                requested_model_name: &r.requested_model_name,
                resolved_patch_suffix: &r.resolved_patch_suffix,
                upstream_reported_model: &r.upstream_reported_model,
                operation: r.operation,
                status: r.status,
                upstream_outcome: r.upstream_outcome,
                actual_response_mode: r.actual_response_mode,
                upstream_http_status: r.upstream_http_status,
                received_at: r.received_at,
                persisted_at: r.persisted_at,
                total_duration_ms: r.total_duration_ms,
            },
            data: CoreData {
                request_record_id: d.request_record_id,
                upstream_request_sent_after_ms: r.upstream_request_sent_after_ms,
                first_response_body_after_ms: d.first_response_body_after_ms,
                first_token_after_ms: d.first_token_after_ms,
                usage_status: d.usage_status,
                known_token_lower_bound: d.known_token_lower_bound,
                known_input_tokens: d.known_input_tokens,
                known_cache_read_input_tokens: d.known_cache_read_input_tokens,
                known_output_tokens: d.known_output_tokens,
                known_input_images: d.known_input_images,
                known_output_images: d.known_output_images,
                primary_output_tokens: d.primary_output_tokens,
                pricing_currency_code: d.pricing_currency_code,
                wallet_currency_code: d.wallet_currency_code,
                pricing_amount_picos: d.pricing_amount_picos,
                cost_amount_picos: d.cost_amount_picos,
                wallet_amount_picos: d.wallet_amount_picos,
                pricing_usd_amount_picos: d.pricing_usd_amount_picos,
                cost_usd_amount_picos: d.cost_usd_amount_picos,
                wallet_usd_amount_picos: d.wallet_usd_amount_picos,
                pricing_status: d.pricing_status,
                cost_status: d.cost_status,
                wallet_settlement_status: d.wallet_settlement_status,
                has_pricing_adjustment: d.has_pricing_adjustment,
                primary_pricing_issue_flags: d.primary_pricing_issue_flags,
                detail_json: &d.detail_json,
                billing_json: &d.billing_json,
            },
            tool: input.tool.as_ref(),
            artifacts: &input.artifacts,
        }
    }
}

pub(crate) fn historical_references(input: &TerminalCore<'_>) -> HistoricalReferencesV22 {
    let b = input.data.billing_json;
    HistoricalReferencesV22 {
        primary: OwnerHistoricalReferencesV22 {
            model_version_id: input.record.model_version_id,
            billing_profile_version_id: b.billing_profile_version_id,
            rate_card_version_id: b.rate_card_version_id,
            schedule_version_id: b.schedule.as_ref().map(|s| s.schedule_version_id),
            pricing_adjustment_id: b.pricing_adjustment_id,
        },
        tool: b.tool.as_ref().zip(input.tool.as_ref()).map(|(b, row)| {
            OwnerHistoricalReferencesV22 {
                model_version_id: Some(row.tool_model_version_id),
                billing_profile_version_id: b.billing_profile_version_id,
                rate_card_version_id: b.rate_card_version_id,
                schedule_version_id: b.schedule.as_ref().map(|s| s.schedule_version_id),
                pricing_adjustment_id: b.pricing_adjustment_id,
            }
        }),
        patch_version_ids: input
            .data
            .detail_json
            .patch
            .as_ref()
            .map(|p| p.version_ids.clone())
            .unwrap_or_default(),
        fx_rate_fact_ids: b.fx.iter().map(|r| r.fx_rate_fact_id).collect(),
    }
}
