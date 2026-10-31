use super::*;
use crate::request_evidence::v22::{
    ImageV22, PricingIssueV22, RequestChargeV22, ScheduleReferenceV22, UsageV22,
};
use serde::{Deserialize, Serialize};

macro_rules! billing {
    ($name:ident { $($extra:tt)* }) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            #[serde(skip_serializing_if = "Option::is_none")]
            pub billing_profile_version_id: Option<FactIdV22>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub rate_card_version_id: Option<FactIdV22>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub schedule: Option<ScheduleReferenceV22>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub pricing_adjustment_id: Option<FactIdV22>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub adjustment_factor_ppm: Option<u32>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub usage: Vec<UsageV22>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub images: Vec<ImageV22>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub issues: Vec<PricingIssueV22>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub request_charge: Option<RequestChargeV22>,
            $($extra)*
        }
        impl $name {
            pub fn validate(&self) -> Result<(), EvidenceV24Error> {
                crate::request_evidence::v22::validate::validate_owner_structure(
                    &crate::request_evidence::v22::validate::Owner {
                        profile: self.billing_profile_version_id, card: self.rate_card_version_id,
                        schedule: self.schedule.as_ref(), adjustment: self.pricing_adjustment_id,
                        factor: self.adjustment_factor_ppm, usage: &self.usage, images: &self.images,
                        issues: &self.issues, charge: self.request_charge.as_ref(),
                    }
                ).map_err(Into::into)
            }
            pub(crate) fn historical_references(&self, model_version_id: Option<FactIdV22>) -> crate::request_evidence::v22::OwnerHistoricalReferencesV22 {
                crate::request_evidence::v22::OwnerHistoricalReferencesV22 {
                    model_version_id, billing_profile_version_id: self.billing_profile_version_id,
                    rate_card_version_id: self.rate_card_version_id,
                    schedule_version_id: self.schedule.as_ref().map(|s| s.schedule_version_id),
                    pricing_adjustment_id: self.pricing_adjustment_id,
                }
            }
            pub(crate) fn owned_bytes(&self, size: &mut crate::request_evidence::v22::memory::OwnedBytesV22) -> Result<(), EvidenceV24Error> {
                size.usages(&self.usage)?;
                size.images(&self.images)?;
                size.issues(&self.issues)?;
                if let Some(charge) = &self.request_charge { size.issues(&charge.issues)?; }
                Ok(())
            }
        }
    };
}
billing!(BillingV24 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxReferenceV24>,
});
billing!(ToolBillingV24 {});

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxUseV24 {
    PricingToUsd,
    UsdToWallet,
    /// Retained historical FX purposes; V24 rating does not execute these paths.
    PrimaryToWallet,
    WalletToUsd,
    ToolToPricing,
    ToolToWallet,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxIssueCodeV24 {
    Overflow,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxIssueV24 {
    /// None selects the primary owner; Some selects a stable tool ordinal.
    pub tool_ordinal: Option<u32>,
    #[serde(rename = "use")]
    pub usage: FxUseV24,
    pub code: FxIssueCodeV24,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxReferenceV24 {
    pub fx_rate_fact_id: FactIdV22,
    pub uses: Vec<FxOwnerUseV24>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<FxIssueV24>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxOwnerUseV24 {
    pub tool_ordinal: Option<u32>,
    #[serde(rename = "use")]
    pub usage: FxUseV24,
}
