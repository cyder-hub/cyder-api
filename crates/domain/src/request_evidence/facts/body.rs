use super::*;
use crate::usage::observation::{
    ImageResultClass, ImageResultSource, ImageSpecSource, UsageCache, UsageDirection, UsageMeasure,
    UsageModality, UsagePurpose, UsageQuantitySource, UsageUnknownReason,
};
use serde::{Deserialize, Serialize};

// A lossless length-prefixed identity can combine the two old 128-byte
// namespace/native-id fields: "128:" + namespace + native_id. This preserves
// the old total bound without hashing, truncating or using an array ordinal.
pub const MAX_IMAGE_RESULT_ID_BYTES: usize = 2 * crate::usage::observation::MAX_USAGE_ID_BYTES + 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageDimension {
    pub measure: UsageMeasure,
    pub direction: UsageDirection,
    pub modality: UsageModality,
    pub cache_kind: UsageCache,
    pub purpose: UsagePurpose,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingUsageRole {
    Chargeable,
    Detail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingPrice {
    pub unit_amount_picos: Nonnegative,
    pub amount_picos: Nonnegative,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingIssueCode {
    ComponentMismatch,
    MissingBinding,
    MissingPrice,
    UnknownSpec,
    UnmatchedSpec,
    TierBasisUnknown,
    ImageQuantityConflict,
    UsageConflict,
    Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchPriceBasis {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_total_tokens: Option<Nonnegative>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_spec: Option<BillingImageSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingIssue {
    pub code: PricingIssueCode,
    /// Only owner-level issues need a selector; nested locations imply it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<UsageDimension>,
    /// Keep the actual pre-dispatch basis rather than replacing it at terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_dispatch: Option<DispatchPriceBasis>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingUsage {
    pub measure: UsageMeasure,
    pub direction: UsageDirection,
    pub modality: UsageModality,
    pub cache_kind: UsageCache,
    pub purpose: UsagePurpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounting_role: Option<BillingUsageRole>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<Nonnegative>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<UsageQuantitySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown_reason: Option<UsageUnknownReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<BillingPrice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssue>,
}
impl BillingUsage {
    pub fn dimension(&self) -> UsageDimension {
        UsageDimension {
            measure: self.measure,
            direction: self.direction,
            modality: self.modality,
            cache_kind: self.cache_kind,
            purpose: self.purpose,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingImageDimensions {
    pub width: u32,
    pub height: u32,
    pub source: ImageSpecSource,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingImageLabel {
    pub value: String,
    pub source: ImageSpecSource,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingImageSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<BillingImageDimensions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<BillingImageLabel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<BillingImageLabel>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BillingImage {
    pub result_id: String,
    pub result_class: ImageResultClass,
    pub source: ImageResultSource,
    pub downstream_materialized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<BillingImageSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<BillingPrice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssue>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestCharge {
    pub unit_amount_picos: Nonnegative,
    pub amount_picos: Nonnegative,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssue>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleReference {
    pub schedule_version_id: FactId,
    pub matched: bool,
}
