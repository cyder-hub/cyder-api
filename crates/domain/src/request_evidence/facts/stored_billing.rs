use super::*;

use serde::{Deserialize, Serialize, ser::SerializeMap};

/// These identities have ordinary columns and never enter a stored billing body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BillingReferences {
    pub rate_card_version_id: Option<FactId>,
    pub pricing_adjustment_id: Option<FactId>,
}

macro_rules! stored_body {
    ($owned:ident, $view:ident, $full:ident, $extras:ident, [$($extra:ident),*] { $($fields:tt)* }) => {
        #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct $owned {
            #[serde(skip_serializing_if = "Option::is_none")]
            pub billing_profile_version_id: Option<FactId>,
            #[serde(skip_serializing_if = "Option::is_none")]
            pub schedule: Option<ScheduleReference>,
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
            $($fields)*
        }
        impl $owned {
            /// Decoding checks shape; ownership relationships need the ordinary columns.
            pub fn decode(input: &[u8]) -> Result<Self, EvidenceError> {
                let value = crate::request_evidence::facts::decode_object_with_arrays(input, &[])?;
                serde_json::from_value(value)
                    .map_err(|_| invalid("billing_body", "invalid closed JSON field type"))
            }
            pub fn assemble(self, references: BillingReferences) -> Result<$full, EvidenceError> {
                let billing = $full {
                    rate_card_version_id: references.rate_card_version_id,
                    pricing_adjustment_id: references.pricing_adjustment_id,
                    billing_profile_version_id: self.billing_profile_version_id,
                    schedule: self.schedule,
                    adjustment_factor_permille: self.adjustment_factor_permille,
                    usage: self.usage, images: self.images, issues: self.issues,
                    request_charge: self.request_charge,
                    $($extra: self.$extra,)*
                };
                billing.validate()?;
                Ok(billing)
            }
        }
        pub struct $view<'a>(&'a $full);
        impl Serialize for $view<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let body = self.0;
                let mut map = serializer.serialize_map(None)?;
                macro_rules! optional {
                    ($field:ident) => {
                        if body.$field.is_some() { map.serialize_entry(stringify!($field), &body.$field)?; }
                    };
                }
                optional!(billing_profile_version_id);
                optional!(schedule);
                optional!(adjustment_factor_permille);
                optional!(request_charge);
                if !body.usage.is_empty() { map.serialize_entry("usage", &body.usage)?; }
                if !body.images.is_empty() { map.serialize_entry("images", &body.images)?; }
                if !body.issues.is_empty() { map.serialize_entry("issues", &body.issues)?; }
                $extras(&mut map, body)?;
                map.end()
            }
        }
        impl $full {
            pub fn references(&self) -> BillingReferences {
                BillingReferences { rate_card_version_id: self.rate_card_version_id, pricing_adjustment_id: self.pricing_adjustment_id }
            }
            /// Borrow the validated owner without copying its potentially large vectors.
            pub fn stored_body(&self) -> $view<'_> { $view(self) }
        }
    };
}

stored_body!(StoredBillingBody, StoredBillingBodyRef, Billing, primary_extras, [pricing_at, fx] {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<FxReference>,
});
stored_body!(StoredToolBillingBody, StoredToolBillingBodyRef, ToolBilling, tool_extras, [] {});

fn primary_extras<M: SerializeMap>(map: &mut M, body: &Billing) -> Result<(), M::Error> {
    if body.pricing_at.is_some() {
        map.serialize_entry("pricing_at", &body.pricing_at)?;
    }
    if !body.fx.is_empty() {
        map.serialize_entry("fx", &body.fx)?;
    }
    Ok(())
}
fn tool_extras<M: SerializeMap>(_map: &mut M, _body: &ToolBilling) -> Result<(), M::Error> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(value: i64) -> FactId {
        FactId::try_new(value).unwrap()
    }

    #[test]
    fn stored_bodies_exclude_column_references_and_complete_api_keeps_decimal_ids() {
        let full = Billing {
            billing_profile_version_id: Some(id(10)),
            rate_card_version_id: Some(id(20)),
            pricing_adjustment_id: Some(id(30)),
            adjustment_factor_permille: Some(1000),
            pricing_at: Some(40),
            ..Default::default()
        };
        full.validate().unwrap();
        let stored = serde_json::to_value(full.stored_body()).unwrap();
        assert_eq!(
            stored,
            json!({"billing_profile_version_id":"10","adjustment_factor_permille":1000,"pricing_at":40})
        );
        let restored = StoredBillingBody::decode(&serde_json::to_vec(&stored).unwrap())
            .unwrap()
            .assemble(full.references())
            .unwrap();
        assert_eq!(restored, full);
        let api = serde_json::to_value(&restored).unwrap();
        assert_eq!(api["rate_card_version_id"], "20");
        assert_eq!(api["pricing_adjustment_id"], "30");
        let tool = ToolBilling {
            billing_profile_version_id: full.billing_profile_version_id,
            rate_card_version_id: full.rate_card_version_id,
            pricing_adjustment_id: full.pricing_adjustment_id,
            adjustment_factor_permille: full.adjustment_factor_permille,
            ..Default::default()
        };
        let stored = serde_json::to_vec(&tool.stored_body()).unwrap();
        assert_eq!(
            StoredToolBillingBody::decode(&stored)
                .unwrap()
                .assemble(tool.references())
                .unwrap(),
            tool
        );
        assert_eq!(
            serde_json::to_value(tool.stored_body()).unwrap(),
            json!({"billing_profile_version_id":"10","adjustment_factor_permille":1000})
        );
    }

    #[test]
    fn stored_decode_rejects_reference_keys_duplicates_null_collections_and_positional_arrays() {
        for bytes in [
            br#"{"rate_card_version_id":null}"#.as_slice(),
            br#"{"pricing_adjustment_id":"1"}"#,
            br#"{"unexpected":1}"#,
            br#"{"billing_profile_version_id":"1","billing_profile_version_id":"1"}"#,
            br#"{"usage":null}"#,
            br#"{"images":null}"#,
            br#"{"issues":null}"#,
            br#"[]"#,
            br#"{"schedule":["1",true]}"#,
        ] {
            assert!(StoredBillingBody::decode(bytes).is_err());
            assert!(StoredToolBillingBody::decode(bytes).is_err());
        }
        assert!(StoredToolBillingBody::decode(br#"{"pricing_at":1}"#).is_err());
        assert!(StoredToolBillingBody::decode(br#"{"fx":[]}"#).is_err());
        assert!(StoredBillingBody::decode(br#"{"fx":null}"#).is_err());
        let empty=StoredBillingBody::decode(br#"{"billing_profile_version_id":null,"schedule":null,"adjustment_factor_permille":null,"request_charge":null,"pricing_at":null}"#).unwrap();
        assert_eq!(serde_json::to_value(empty).unwrap(), json!({}));
    }

    #[test]
    fn references_are_assembled_before_relationship_validation_and_adjustments_need_no_card() {
        let bytes = br#"{"billing_profile_version_id":"10","adjustment_factor_permille":0}"#;
        let references = BillingReferences {
            rate_card_version_id: None,
            pricing_adjustment_id: Some(id(30)),
        };
        StoredBillingBody::decode(bytes)
            .unwrap()
            .assemble(references)
            .unwrap();
        assert!(
            StoredBillingBody::decode(bytes)
                .unwrap()
                .assemble(BillingReferences::default())
                .is_err()
        );
        assert!(
            StoredBillingBody::decode(b"{}")
                .unwrap()
                .assemble(references)
                .is_err()
        );
        let bytes=br#"{"billing_profile_version_id":"10","schedule":{"schedule_version_id":"40","matched":false}}"#;
        assert!(
            StoredBillingBody::decode(bytes)
                .unwrap()
                .assemble(BillingReferences::default())
                .is_err()
        );
        StoredBillingBody::decode(bytes)
            .unwrap()
            .assemble(BillingReferences {
                rate_card_version_id: Some(id(20)),
                pricing_adjustment_id: None,
            })
            .unwrap();
    }

    #[test]
    fn fx_uses_are_the_two_actual_owner_conversion_steps() {
        let uses = [FxUse::PricingToUsd, FxUse::UsdToWallet];
        assert_eq!(
            serde_json::to_value(uses).unwrap(),
            json!(["PRICING_TO_USD", "USD_TO_WALLET"])
        );
        assert!(serde_json::from_value::<FxUse>(json!("UNSUPPORTED")).is_err());
    }

    #[test]
    fn fully_populated_stored_bodies_have_exact_nine_and_seven_keys() {
        let value = json!({
            "billing_profile_version_id":"10", "rate_card_version_id":"20", "pricing_adjustment_id":"30",
            "schedule":{"schedule_version_id":"40","matched":false},"adjustment_factor_permille":0,
            "usage":[{"measure":"TOKEN","direction":"OUTPUT","modality":"TEXT","cache_kind":"NOT_APPLICABLE","purpose":"STANDARD","accounting_role":"CHARGEABLE","quantity":"0","source":"PROVIDER_REPORTED","price":{"unit_amount_picos":"0","amount_picos":"0"}}],
            "images":[{"result_id":"6:native1","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":false}],
            "issues":[{"code":"MISSING_PRICE"}],"request_charge":{"unit_amount_picos":"0","amount_picos":"0"},
            "pricing_at":50,"fx":[{"fx_rate_fact_id":"60","uses":[{"tool_ordinal":null,"use":"PRICING_TO_USD"}]}]
        });
        let full: Billing = serde_json::from_value(value.clone()).unwrap();
        full.validate().unwrap();
        let stored = serde_json::to_value(full.stored_body()).unwrap();
        let expected:std::collections::BTreeSet<_>="billing_profile_version_id schedule adjustment_factor_permille usage images issues request_charge pricing_at fx".split_whitespace().collect();
        assert_eq!(
            stored
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            expected
        );
        assert_eq!(
            StoredBillingBody::decode(&serde_json::to_vec(&stored).unwrap())
                .unwrap()
                .assemble(full.references())
                .unwrap(),
            full
        );
        let mut tool = value;
        tool.as_object_mut().unwrap().remove("pricing_at");
        tool.as_object_mut().unwrap().remove("fx");
        let full: ToolBilling = serde_json::from_value(tool).unwrap();
        let stored = serde_json::to_value(full.stored_body()).unwrap();
        assert_eq!(stored.as_object().unwrap().len(), 7);
        assert_eq!(
            StoredToolBillingBody::decode(&serde_json::to_vec(&stored).unwrap())
                .unwrap()
                .assemble(full.references())
                .unwrap(),
            full
        );
    }
}
