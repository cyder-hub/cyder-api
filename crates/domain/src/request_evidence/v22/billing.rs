use super::*;
use crate::usage::v2::{
    ImageResultClass, ImageResultSource, ImageSpecSource, UsageCache, UsageDirection, UsageMeasure,
    UsageModality, UsagePurpose, UsageQuantitySource, UsageUnknownReason,
};
use serde::{Deserialize, Serialize};

// A lossless length-prefixed identity can combine the two old 128-byte
// namespace/native-id fields: "128:" + namespace + native_id. This preserves
// the old total bound without hashing, truncating or using an array ordinal.
pub const MAX_IMAGE_RESULT_ID_V22_BYTES: usize = 2 * crate::usage::v2::MAX_USAGE_ID_BYTES + 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageDimensionV22 {
    pub measure: UsageMeasure,
    pub direction: UsageDirection,
    pub modality: UsageModality,
    pub cache_kind: UsageCache,
    pub purpose: UsagePurpose,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingUsageRoleV22 {
    Chargeable,
    Detail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceV22 {
    pub unit_amount_picos: NonnegativeV22,
    pub amount_picos: NonnegativeV22,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingIssueCodeV22 {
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
pub struct DispatchPriceBasisV22 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_total_tokens: Option<NonnegativeV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_spec: Option<ImageSpecV22>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingIssueV22 {
    pub code: PricingIssueCodeV22,
    /// Only owner-level issues need a selector; nested locations imply it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<UsageDimensionV22>,
    /// Keep the actual pre-dispatch basis rather than replacing it at terminal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_dispatch: Option<DispatchPriceBasisV22>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageV22 {
    pub measure: UsageMeasure,
    pub direction: UsageDirection,
    pub modality: UsageModality,
    pub cache_kind: UsageCache,
    pub purpose: UsagePurpose,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounting_role: Option<BillingUsageRoleV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<NonnegativeV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<UsageQuantitySource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown_reason: Option<UsageUnknownReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<PriceV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssueV22>,
}
impl UsageV22 {
    pub fn dimension(&self) -> UsageDimensionV22 {
        UsageDimensionV22 {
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
pub struct ImageDimensionsV22 {
    pub width: u32,
    pub height: u32,
    pub source: ImageSpecSource,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageLabelV22 {
    pub value: String,
    pub source: ImageSpecSource,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSpecV22 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<ImageDimensionsV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<ImageLabelV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<ImageLabelV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageV22 {
    pub result_id: String,
    pub result_class: ImageResultClass,
    pub source: ImageResultSource,
    pub downstream_materialized: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<ImageSpecV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<PriceV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssueV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestChargeV22 {
    pub unit_amount_picos: NonnegativeV22,
    pub amount_picos: NonnegativeV22,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<PricingIssueV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleReferenceV22 {
    pub schedule_version_id: FactIdV22,
    pub matched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxUseV22 {
    ToolToPricing,
    PrimaryToWallet,
    ToolToWallet,
    PricingToUsd,
    WalletToUsd,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxIssueCodeV22 {
    Overflow,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxIssueV22 {
    #[serde(rename = "use")]
    pub usage: FxUseV22,
    pub code: FxIssueCodeV22,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FxReferenceV22 {
    pub fx_rate_fact_id: FactIdV22,
    pub uses: Vec<FxUseV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<FxIssueV22>,
}

// Shared fields are expanded into the two wire shapes. There is no persisted
// owner/component object around the primary, nor any recursive tool object.
macro_rules! billing_shape {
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
            $($extra)*
        }
    };
}
billing_shape!(BillingV22 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_charge: Option<RequestChargeV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolBillingV22>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxReferenceV22>,
});
billing_shape!(ToolBillingV22 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_currency_code: Option<MoneyCurrencyV22>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wallet_amount_picos: Option<NonnegativeV22>,
});

impl BillingV22 {
    /// Statistics decode only the selected billing body, without reading Patch/detail data.
    pub fn decode(input: &[u8]) -> Result<Self, EvidenceV22Error> {
        let value = super::decode_object(input)?;
        let billing = serde_json::from_value(value)
            .map_err(|_| super::invalid("billing_json", "invalid closed billing field type"))?;
        super::validate::validate_billing_body(&billing)?;
        Ok(billing)
    }
}

#[cfg(test)]
mod read_tests {
    use super::*;
    #[test]
    fn standalone_billing_keeps_closed_objects_and_actual_quantity_price_invariants() {
        let valid = br#"{"usage":[{"measure":"TOKEN","direction":"INPUT","modality":"TEXT","cache_kind":"UNCACHED","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"15","source":"PROVIDER_REPORTED"}]}"#;
        assert_eq!(
            BillingV22::decode(valid).unwrap().usage[0]
                .quantity
                .unwrap()
                .get(),
            15
        );
        for bad in [
            r#"[]"#,
            r#"{"usage":[],"usage":[]}"#,
            r#"{"component_id":"1"}"#,
            r#"{"usage":[["TOKEN","INPUT","TEXT","UNCACHED","STANDARD","CHARGEABLE","15","PROVIDER_REPORTED"]]}"#,
            r#"{"request_charge":{"unit_amount_picos":"1","amount_picos":"1"}}"#,
        ] {
            assert!(BillingV22::decode(bad.as_bytes()).is_err(), "{bad}");
        }
        let bad = std::str::from_utf8(valid)
            .unwrap()
            .replace("PROVIDER_REPORTED", "NOT_OBSERVED");
        assert!(BillingV22::decode(bad.as_bytes()).is_err());
    }
}
