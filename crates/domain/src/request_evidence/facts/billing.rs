use super::*;

use serde::{Deserialize, Serialize};

macro_rules! billing {
    ($name:ident { $($extra:tt)* }) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            #[serde(skip_serializing_if = "Option::is_none")]
            pub billing_profile_version_id: Option<FactId>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub rate_card_version_id: Option<FactId>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub schedule: Option<ScheduleReference>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub pricing_adjustment_id: Option<FactId>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub adjustment_factor_permille: Option<u32>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub usage: Vec<BillingUsage>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub images: Vec<BillingImage>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            pub issues: Vec<PricingIssue>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub request_charge: Option<RequestCharge>,
            $($extra)*
        }
        impl $name {
            pub fn validate(&self) -> Result<(), EvidenceError> {
                crate::request_evidence::facts::body_validation::validate_owner_structure(
                    &crate::request_evidence::facts::body_validation::Owner {
                        profile: self.billing_profile_version_id, card: self.rate_card_version_id,
                        schedule: self.schedule.as_ref(), adjustment: self.pricing_adjustment_id,
                        factor: self.adjustment_factor_permille, usage: &self.usage, images: &self.images,
                        issues: &self.issues, charge: self.request_charge.as_ref(),
                    }
                ).map_err(Into::into)
            }
            pub(crate) fn historical_references(&self, model_version_id: Option<FactId>) -> crate::request_evidence::facts::OwnerHistoricalReferences {
                crate::request_evidence::facts::OwnerHistoricalReferences {
                    model_version_id, billing_profile_version_id: self.billing_profile_version_id,
                    rate_card_version_id: self.rate_card_version_id,
                    schedule_version_id: self.schedule.as_ref().map(|s| s.schedule_version_id),
                    pricing_adjustment_id: self.pricing_adjustment_id,
                }
            }
            pub(crate) fn owned_bytes(&self, size: &mut crate::request_evidence::facts::memory::OwnedBytes) -> Result<(), EvidenceError> {
                size.usages(&self.usage)?;
                size.images(&self.images)?;
                size.issues(&self.issues)?;
                if let Some(charge) = &self.request_charge { size.issues(&charge.issues)?; }
                Ok(())
            }
        }
    };
}
billing!(Billing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxReference>,
});
billing!(ToolBilling {});

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxUse {
    PricingToUsd,
    UsdToWallet,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxIssueCode {
    Overflow,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxIssue {
    /// None selects the primary owner; Some selects a stable tool ordinal.
    pub tool_ordinal: Option<u32>,
    #[serde(rename = "use")]
    pub usage: FxUse,
    pub code: FxIssueCode,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxReference {
    pub fx_rate_fact_id: FactId,
    pub uses: Vec<FxOwnerUse>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<FxIssue>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxOwnerUse {
    pub tool_ordinal: Option<u32>,
    #[serde(rename = "use")]
    pub usage: FxUse,
}
