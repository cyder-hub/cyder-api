use super::*;
use crate::usage::v24::OwnerUsageSummaryV24;
use serde::{Deserialize, Serialize};

/// Exactly 28 SQL columns. Usage and money belong only to the primary model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordDataV24 {
    pub request_record_id: FactIdV22,
    pub record_format_version: u32,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub primary_usage_flags: UsageFlagsV24,
    pub primary_token_lower_bound: NonnegativeV22,
    pub primary_input_tokens: NonnegativeV22,
    pub primary_output_tokens: NonnegativeV22,
    pub primary_uncached_input_tokens: NonnegativeV22,
    pub primary_cache_read_input_tokens: NonnegativeV22,
    pub primary_cache_write_input_tokens: NonnegativeV22,
    pub primary_input_images: NonnegativeV22,
    pub primary_output_images: NonnegativeV22,
    pub primary_pricing_currency_code: Option<MoneyCurrencyV22>,
    pub wallet_currency_code: Option<MoneyCurrencyV22>,
    pub primary_amount_picos: NonnegativeV22,
    pub primary_wallet_amount_picos: NonnegativeV22,
    pub primary_usd_amount_picos: NonnegativeV22,
    pub primary_pricing_status: PricingStatusV22,
    pub primary_cost_status: PricingStatusV22,
    pub primary_wallet_settlement_status: WalletSettlementStatusV22,
    pub accounting_flags: AccountingFlagsV24,
    pub pricing_flags: PricingFlagsV24,
    pub request_transform_status: TransformStatusV23,
    pub response_transform_status: TransformStatusV23,
    pub detail_json: DetailV22,
    pub billing_json: BillingV24,
    pub diagnostic_json: Option<DiagnosticV24>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ToolKindV24 {
    ImageModel,
    AdvisorModel,
    Search,
}
impl ToolKindV24 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ImageModel => "IMAGE_MODEL",
            Self::AdvisorModel => "ADVISOR_MODEL",
            Self::Search => "SEARCH",
        }
    }
}

/// Exactly 26 SQL columns, keyed by parent and stable ordinal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecordToolV24 {
    pub request_record_id: FactIdV22,
    pub tool_ordinal: u32,
    pub tool_kind: ToolKindV24,
    pub model_version_id: Option<FactIdV22>,
    pub upstream_reported_model: Option<String>,
    pub call_count: NonnegativeV22,
    pub usage_flags: UsageFlagsV24,
    pub token_lower_bound: NonnegativeV22,
    pub input_tokens: NonnegativeV22,
    pub output_tokens: NonnegativeV22,
    pub uncached_input_tokens: NonnegativeV22,
    pub cache_read_input_tokens: NonnegativeV22,
    pub cache_write_input_tokens: NonnegativeV22,
    pub input_images: NonnegativeV22,
    pub output_images: NonnegativeV22,
    pub pricing_currency_code: Option<MoneyCurrencyV22>,
    pub amount_picos: NonnegativeV22,
    pub wallet_amount_picos: NonnegativeV22,
    pub usd_amount_picos: NonnegativeV22,
    pub pricing_status: PricingStatusV22,
    pub cost_status: PricingStatusV22,
    pub wallet_settlement_status: WalletSettlementStatusV22,
    pub accounting_flags: AccountingFlagsV24,
    pub pricing_flags: PricingFlagsV24,
    pub detail_json: ToolDetailV24,
    pub billing_json: ToolBillingV24,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDetailV24 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub producer_profile: Option<crate::usage::v2::UsageProducerProfileV2>,
}

/// Borrow-free projection of saved ordinary money columns; no status or usage gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerMoneyV24 {
    pub pricing_currency: Option<MoneyCurrencyV22>,
    pub wallet_currency: Option<MoneyCurrencyV22>,
    pub amount_picos: NonnegativeV22,
    pub wallet_amount_picos: NonnegativeV22,
    pub usd_amount_picos: NonnegativeV22,
    pub accounting_flags: AccountingFlagsV24,
}
impl OwnerMoneyV24 {
    pub fn validate(self) -> Result<(), EvidenceV24Error> {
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
impl RequestRecordDataV24 {
    pub fn usage(&self) -> OwnerUsageSummaryV24 {
        OwnerUsageSummaryV24 {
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
    pub fn money(&self) -> OwnerMoneyV24 {
        OwnerMoneyV24 {
            pricing_currency: self.primary_pricing_currency_code,
            wallet_currency: self.wallet_currency_code,
            amount_picos: self.primary_amount_picos,
            wallet_amount_picos: self.primary_wallet_amount_picos,
            usd_amount_picos: self.primary_usd_amount_picos,
            accounting_flags: self.accounting_flags,
        }
    }
}
impl RequestRecordToolV24 {
    pub fn usage(&self) -> OwnerUsageSummaryV24 {
        OwnerUsageSummaryV24 {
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
    pub fn money(&self, wallet_currency: Option<MoneyCurrencyV22>) -> OwnerMoneyV24 {
        OwnerMoneyV24 {
            pricing_currency: self.pricing_currency_code,
            wallet_currency,
            amount_picos: self.amount_picos,
            wallet_amount_picos: self.wallet_amount_picos,
            usd_amount_picos: self.usd_amount_picos,
            accounting_flags: self.accounting_flags,
        }
    }
}
