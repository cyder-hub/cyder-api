use super::*;
use crate::usage::owners::OwnerUsageSummary;
use crate::{channel::ChannelApiId, enums::*};

use serde::{Deserialize, Serialize};
/// Exactly the 30 ordinary root columns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordFact {
    pub record_id: FactId,
    pub request_id: super::super::RequestRecordId,
    pub client_request_id: Option<String>,
    pub user_id: FactId,
    pub api_key_id: Option<FactId>,
    pub api_key_credential_id: Option<FactId>,
    pub logical_model_id: Option<FactId>,
    pub logical_model_version_id: Option<FactId>,
    pub model_id: Option<FactId>,
    pub model_version_id: Option<FactId>,
    pub provider_id: Option<FactId>,
    pub provider_version_id: Option<FactId>,
    pub provider_credential_id: Option<FactId>,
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
    pub request_source: RequestSource,
    pub upstream_request_sent_after_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestFactOwner {
    Consumer {
        user_id: FactId,
        api_key_id: FactId,
        api_key_credential_id: FactId,
    },
    DiagnosticActor {
        user_id: FactId,
    },
}

impl RequestRecordFact {
    pub fn owner(&self) -> Result<RequestFactOwner, EvidenceError> {
        match (
            self.request_source,
            self.api_key_id,
            self.api_key_credential_id,
        ) {
            (_, Some(api_key_id), Some(api_key_credential_id)) => Ok(RequestFactOwner::Consumer {
                user_id: self.user_id,
                api_key_id,
                api_key_credential_id,
            }),
            (RequestSource::AdminDiagnostic, None, None) => Ok(RequestFactOwner::DiagnosticActor {
                user_id: self.user_id,
            }),
            _ => Err(invalid(
                "record.identity",
                "invalid consumer credential pair",
            )),
        }
    }
}

/// Complete primary facts; storage splits billing references into ordinary columns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestDataFact {
    pub request_record_id: FactId,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub primary_usage_flags: UsageFlags,
    pub primary_token_lower_bound: Nonnegative,
    pub primary_input_tokens: Nonnegative,
    pub primary_output_tokens: Nonnegative,
    pub primary_uncached_input_tokens: Nonnegative,
    pub primary_cache_read_input_tokens: Nonnegative,
    pub primary_cache_write_input_tokens: Nonnegative,
    pub primary_input_images: Nonnegative,
    pub primary_output_images: Nonnegative,
    pub primary_pricing_currency_code: Option<MoneyCurrency>,
    pub wallet_currency_code: Option<MoneyCurrency>,
    pub primary_amount_picos: Nonnegative,
    pub primary_wallet_amount_picos: Nonnegative,
    pub primary_usd_amount_picos: Nonnegative,
    pub primary_pricing_status: PricingStatus,
    pub primary_cost_status: PricingStatus,
    pub primary_wallet_settlement_status: WalletSettlementStatus,
    pub accounting_flags: AccountingFlags,
    pub pricing_flags: PricingFlags,
    pub request_transform_status: TransformStatus,
    pub response_transform_status: TransformStatus,
    pub detail_json: RequestDetail,
    pub billing_json: Billing,
    pub diagnostic_json: Option<Diagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ToolKind {
    ImageModel,
    AdvisorModel,
    Search,
}
impl ToolKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ImageModel => "IMAGE_MODEL",
            Self::AdvisorModel => "ADVISOR_MODEL",
            Self::Search => "SEARCH",
        }
    }
}

/// Complete tool facts, keyed by parent and stable ordinal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestToolFact {
    pub request_record_id: FactId,
    pub tool_ordinal: u32,
    pub tool_kind: ToolKind,
    pub model_version_id: Option<FactId>,
    pub upstream_reported_model: Option<String>,
    pub call_count: Nonnegative,
    pub usage_flags: UsageFlags,
    pub token_lower_bound: Nonnegative,
    pub input_tokens: Nonnegative,
    pub output_tokens: Nonnegative,
    pub uncached_input_tokens: Nonnegative,
    pub cache_read_input_tokens: Nonnegative,
    pub cache_write_input_tokens: Nonnegative,
    pub input_images: Nonnegative,
    pub output_images: Nonnegative,
    pub pricing_currency_code: Option<MoneyCurrency>,
    pub amount_picos: Nonnegative,
    pub wallet_amount_picos: Nonnegative,
    pub usd_amount_picos: Nonnegative,
    pub pricing_status: PricingStatus,
    pub cost_status: PricingStatus,
    pub wallet_settlement_status: WalletSettlementStatus,
    pub accounting_flags: AccountingFlags,
    pub pricing_flags: PricingFlags,
    pub detail_json: ToolDetail,
    pub billing_json: ToolBilling,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer_profile: Option<crate::usage::observation::UsageProducerProfile>,
}

/// Borrow-free projection of saved ordinary money columns; no status or usage gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerMoney {
    pub pricing_currency: Option<MoneyCurrency>,
    pub wallet_currency: Option<MoneyCurrency>,
    pub amount_picos: Nonnegative,
    pub wallet_amount_picos: Nonnegative,
    pub usd_amount_picos: Nonnegative,
    pub accounting_flags: AccountingFlags,
}
impl OwnerMoney {
    pub fn validate(self) -> Result<(), EvidenceError> {
        self.accounting_flags
            .validate_wallet(self.wallet_amount_picos.get())?;
        if (self.amount_picos.get() > 0 || self.usd_amount_picos.get() > 0)
            && self.pricing_currency.is_none()
            || self.wallet_amount_picos.get() > 0 && self.wallet_currency.is_none()
        {
            return Err(invalid(
                "money.currency",
                "positive saved money needs its currency",
            ));
        }
        Ok(())
    }
}
impl RequestDataFact {
    pub fn usage(&self) -> OwnerUsageSummary {
        OwnerUsageSummary {
            flags: self.primary_usage_flags,
            values: [
                self.primary_token_lower_bound,
                self.primary_input_tokens,
                self.primary_output_tokens,
                self.primary_uncached_input_tokens,
                self.primary_cache_read_input_tokens,
                self.primary_cache_write_input_tokens,
                self.primary_input_images,
                self.primary_output_images,
            ],
        }
    }
    pub fn money(&self) -> OwnerMoney {
        OwnerMoney {
            pricing_currency: self.primary_pricing_currency_code,
            wallet_currency: self.wallet_currency_code,
            amount_picos: self.primary_amount_picos,
            wallet_amount_picos: self.primary_wallet_amount_picos,
            usd_amount_picos: self.primary_usd_amount_picos,
            accounting_flags: self.accounting_flags,
        }
    }
}
impl RequestToolFact {
    pub fn usage(&self) -> OwnerUsageSummary {
        OwnerUsageSummary {
            flags: self.usage_flags,
            values: [
                self.token_lower_bound,
                self.input_tokens,
                self.output_tokens,
                self.uncached_input_tokens,
                self.cache_read_input_tokens,
                self.cache_write_input_tokens,
                self.input_images,
                self.output_images,
            ],
        }
    }
    pub fn money(&self, wallet_currency: Option<MoneyCurrency>) -> OwnerMoney {
        OwnerMoney {
            pricing_currency: self.pricing_currency_code,
            wallet_currency,
            amount_picos: self.amount_picos,
            wallet_amount_picos: self.wallet_amount_picos,
            usd_amount_picos: self.usd_amount_picos,
            accounting_flags: self.accounting_flags,
        }
    }
}
