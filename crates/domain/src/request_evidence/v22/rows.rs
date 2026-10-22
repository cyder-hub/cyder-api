use super::*;
use crate::{channel::ChannelApiId, enums::*};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageStatusV22 {
    FinalComplete,
    FinalPartial,
    NonFinal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingStatusV22 {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    NotBillable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WalletSettlementStatusV22 {
    NotRequired,
    Settled,
    PartiallySettled,
    Unsettled,
}

/// Exactly the 28 ordinary root columns. Ownership is authenticated User/Key identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordV22 {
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
}

/// Exactly 28 data columns; absence is SQL NULL, never an invented zero usage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordDataV22 {
    pub request_record_id: FactIdV22,
    pub record_format_version: u32,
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
    pub detail_json: DetailV22,
    pub billing_json: BillingV22,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordToolV22 {
    pub request_record_id: FactIdV22,
    pub tool_model_version_id: FactIdV22,
    pub tool_pricing_usd_amount_picos: Option<NonnegativeV22>,
    pub tool_cost_usd_amount_picos: Option<NonnegativeV22>,
    pub tool_wallet_usd_amount_picos: Option<NonnegativeV22>,
    pub primary_pricing_status: PricingStatusV22,
    pub tool_pricing_status: PricingStatusV22,
    pub primary_cost_status: PricingStatusV22,
    pub tool_cost_status: PricingStatusV22,
    pub primary_wallet_settlement_status: WalletSettlementStatusV22,
    pub tool_wallet_settlement_status: WalletSettlementStatusV22,
    pub tool_pricing_issue_flags: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestArtifactV22 {
    pub request_record_id: FactIdV22,
    pub artifact_kind: super::super::ArtifactKindV4,
    pub storage_backend: Option<super::super::ArtifactStorageBackendV4>,
    pub object_state: super::super::ArtifactObjectStateV4,
    pub object_state_updated_at: i64,
    pub captured_at: i64,
    pub partial_reason: Option<super::super::ArtifactPartialReasonV4>,
    pub failure_code: Option<super::super::ArtifactFailureCodeV4>,
    pub content_type: super::super::ArtifactContentTypeV4,
    pub content_encoding: super::super::ArtifactContentEncodingV4,
    pub original_size_bytes: Option<NonnegativeV22>,
    pub stored_size_bytes: Option<NonnegativeV22>,
    pub content_sha256: Option<String>,
    pub object_sha256: Option<String>,
}

impl RequestArtifactV22 {
    /// Projects an actual capture into the sole native metadata row.
    pub fn from_capture(
        record_id: FactIdV22,
        request: &super::super::RequestRecordId,
        capture: &super::super::ArtifactInitialManifestV4,
    ) -> Result<Self, EvidenceV22Error> {
        capture
            .validate()
            .map_err(|_| super::invalid("artifact", "invalid captured facts"))?;
        if capture.request_id() != request {
            return Err(super::invalid(
                "artifact.request_id",
                "capture belongs to another request",
            ));
        }
        let row = Self {
            request_record_id: record_id,
            artifact_kind: capture.artifact_kind(),
            storage_backend: capture.storage_backend(),
            object_state: capture.initial_object_state(),
            object_state_updated_at: capture.captured_at(),
            captured_at: capture.captured_at(),
            partial_reason: capture.partial_reason(),
            failure_code: capture.failure_code(),
            content_type: capture.content_type(),
            content_encoding: capture.content_encoding(),
            original_size_bytes: capture
                .original_size_bytes()
                .map(NonnegativeV22::try_new)
                .transpose()?,
            stored_size_bytes: capture
                .stored_size_bytes()
                .map(NonnegativeV22::try_new)
                .transpose()?,
            content_sha256: capture.content_sha256().map(str::to_owned),
            object_sha256: capture.object_sha256().map(str::to_owned),
        };
        row.validate_for_request(request)?;
        Ok(row)
    }
    /// Capture outcome is derived from its mutually exclusive facts, not stored.
    pub const fn capture_outcome(&self) -> super::super::ArtifactCaptureOutcomeV4 {
        if self.failure_code.is_some() {
            super::super::ArtifactCaptureOutcomeV4::Failed
        } else if self.partial_reason.is_some() {
            super::super::ArtifactCaptureOutcomeV4::Partial
        } else {
            super::super::ArtifactCaptureOutcomeV4::Complete
        }
    }
    pub fn validate_for_request(
        &self,
        request: &super::super::RequestRecordId,
    ) -> Result<(), EvidenceV22Error> {
        super::validate::validate_artifact(self, request)
    }
}
