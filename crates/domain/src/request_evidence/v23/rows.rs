use super::*;
use crate::{channel::ChannelApiId, enums::*, request_evidence::v22::*};
use serde::{Deserialize, Serialize};

/// Exactly the 30 ordinary root columns. Ownership is authenticated User/Key identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordV23 {
    pub record_id: FactIdV22,
    pub request_id: super::super::RequestRecordId,
    pub client_request_id: Option<String>,
    pub user_id: FactIdV22,
    pub api_key_id: FactIdV22,
    pub api_key_credential_id: FactIdV22,
    pub logical_model_id: Option<FactIdV22>,
    pub logical_model_version_id: Option<FactIdV22>,
    pub model_id: Option<FactIdV22>,
    pub model_version_id: Option<FactIdV22>,
    pub provider_id: Option<FactIdV22>,
    pub provider_version_id: Option<FactIdV22>,
    pub provider_credential_id: Option<FactIdV22>,
    pub api_id: Option<ChannelApiId>,
    pub requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub upstream_reported_model: Option<String>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub status: RequestRecordStatus,
    pub visibility: ResponseVisibility,
    pub error_code: Option<ProxyErrorCode>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub upstream_http_status: Option<u16>,
    pub received_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
    pub request_source: RequestSourceV23,
    pub upstream_request_sent_after_ms: Option<i64>,
}

/// Exactly 30 data columns; absence is SQL NULL, never an invented zero usage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordDataV23 {
    pub request_record_id: FactIdV22,
    pub record_format_version: u32,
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
    pub detail_json: DetailV22,
    pub billing_json: BillingV22,
    pub request_transform_status: TransformStatusV23,
    pub response_transform_status: TransformStatusV23,
    pub diagnostic_json: Option<DiagnosticV23>,
}

pub use crate::request_evidence::v22::{
    RequestArtifactV22 as RequestArtifactV23, RequestRecordToolV22 as RequestRecordToolV23,
};

impl RequestRecordDataV23 {
    /// Extension validation only. The terminal Writer also validates the shared core facts.
    pub fn validate_extensions(&self) -> Result<(), EvidenceV23Error> {
        if self.record_format_version != RECORD_FORMAT_VERSION_V23 {
            return Err(EvidenceV23Error::UnsupportedFormat);
        }
        if let Some(diagnostic) = &self.diagnostic_json {
            let mut normalized = diagnostic.clone();
            normalized.normalize()?;
            if normalized != *diagnostic {
                return Err(EvidenceV23Error::InvalidDiagnostic);
            }
        }
        Ok(())
    }
}
