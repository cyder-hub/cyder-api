//! Bounded hypothetical usage for one successful component. No evidence is created.

use crate::{
    cost::rate_card::v2::{ImageSpecKeyV2, PriceSelectorV2, ValidatedPricingPayloadV2},
    model::BillingScene,
    usage::v2::{
        ImageSpec, ImageSpecSource, ImageSpecValue, NamespacedImageSpecValue, TOKEN_INPUT_TOTAL,
        UsageAccountingRole, UsageQuantity, UsageQuantityKey, UsageQuantitySource,
        UsageQuantityValue, UsageUnknownReason,
    },
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const MAX_SIMULATION_QUANTITIES: usize = 32;
pub const MAX_SIMULATION_IMAGES: usize = 32;

#[derive(Clone, Debug, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum SimulationQuantityValue {
    Known { quantity: String },
    Unknown {},
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimulationQuantity {
    pub key: UsageQuantityKey,
    pub value: SimulationQuantityValue,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimulationUsage {
    #[serde(default)]
    pub quantities: Vec<SimulationQuantity>,
    #[serde(default)]
    pub images: Vec<Option<ImageSpecKeyV2>>,
}

#[derive(Debug, PartialEq, Eq, Error)]
pub enum SimulationUsageError {
    #[error("simulation allows at most 32 quantity keys and 32 image specifications")]
    Limit,
    #[error("simulation quantity keys must be unique and valid for the scene")]
    InvalidKey,
    #[error("quantity must be a nonnegative decimal integer string no larger than i64::MAX")]
    InvalidQuantity,
    #[error("invalid simulation image specification or label")]
    InvalidImage,
    #[error("invalid simulation pricing time")]
    InvalidTime,
}

impl SimulationUsage {
    pub fn validate(&self, scene: BillingScene) -> Result<(), SimulationUsageError> {
        if self.quantities.len() > MAX_SIMULATION_QUANTITIES
            || self.images.len() > MAX_SIMULATION_IMAGES
        {
            return Err(SimulationUsageError::Limit);
        }
        if !self.images.is_empty()
            && !matches!(
                scene,
                BillingScene::Conversation
                    | BillingScene::ImageGeneration
                    | BillingScene::ImageEdit
                    | BillingScene::HostedImageTool
            )
        {
            return Err(SimulationUsageError::InvalidImage);
        }
        let mut keys = BTreeSet::new();
        for quantity in &self.quantities {
            PriceSelectorV2::Usage { key: quantity.key }
                .validate_for_scene(scene)
                .map_err(|_| SimulationUsageError::InvalidKey)?;
            if !keys.insert(quantity.key) {
                return Err(SimulationUsageError::InvalidKey);
            }
            if let SimulationQuantityValue::Known { quantity } = &quantity.value {
                decimal_quantity(quantity)?;
            }
        }
        self.image_specs()?;
        Ok(())
    }

    pub fn normalized_quantities(
        &self,
        pricing: &ValidatedPricingPayloadV2,
        at: i64,
    ) -> Result<Vec<UsageQuantity>, SimulationUsageError> {
        self.validate(pricing.scene())?;
        let (_, profile) = pricing
            .profile_at(at)
            .map_err(|_| SimulationUsageError::InvalidTime)?;
        let mut values = BTreeMap::new();
        for quantity in &self.quantities {
            let value = match &quantity.value {
                SimulationQuantityValue::Known { quantity } => UsageQuantityValue::Known {
                    quantity: decimal_quantity(quantity)?,
                    source: UsageQuantitySource::ProviderReported,
                },
                SimulationQuantityValue::Unknown {} => UsageQuantityValue::Unknown {
                    reason: UsageUnknownReason::NotObserved,
                },
            };
            values.insert(quantity.key, value);
        }
        // Omitted billable selectors mean no use. The aggregate input remains
        // absent so the calculator can derive its basis from cache partitions.
        for item in std::iter::once(&profile.base)
            .chain(&profile.tiers)
            .flat_map(|band| &band.items)
        {
            if let PriceSelectorV2::Usage { key } = item.selector {
                if key != TOKEN_INPUT_TOTAL {
                    values.entry(key).or_insert(UsageQuantityValue::Known {
                        quantity: 0,
                        source: UsageQuantitySource::ProviderReported,
                    });
                }
            }
        }
        if let Some(key) = profile.tier_basis.filter(|key| *key != TOKEN_INPUT_TOTAL) {
            values.entry(key).or_insert(UsageQuantityValue::Known {
                quantity: 0,
                source: UsageQuantitySource::ProviderReported,
            });
        }
        // An entirely omitted input is explicitly zero, rather than an unknown tier basis.
        if profile.tier_basis == Some(TOKEN_INPUT_TOTAL)
            && !values.keys().any(|key| {
                key.measure == TOKEN_INPUT_TOTAL.measure
                    && key.direction == TOKEN_INPUT_TOTAL.direction
                    && key.modality == TOKEN_INPUT_TOTAL.modality
                    && key.purpose == TOKEN_INPUT_TOTAL.purpose
            })
        {
            values.insert(
                TOKEN_INPUT_TOTAL,
                UsageQuantityValue::Known {
                    quantity: 0,
                    source: UsageQuantitySource::ProviderReported,
                },
            );
        }
        Ok(values
            .into_iter()
            .map(|(key, value)| UsageQuantity {
                key,
                value,
                accounting_role: if key == TOKEN_INPUT_TOTAL {
                    UsageAccountingRole::ReconciliationTotal
                } else {
                    UsageAccountingRole::Chargeable
                },
            })
            .collect())
    }

    pub fn normalized_quantities_v4(
        &self,
        scene: BillingScene,
        profile: &crate::cost::rate_card::v4::PriceProfileV4,
    ) -> Result<Vec<UsageQuantity>, SimulationUsageError> {
        self.validate(scene)?;
        let mut values = BTreeMap::new();
        for quantity in &self.quantities {
            let value = match &quantity.value {
                SimulationQuantityValue::Known { quantity } => UsageQuantityValue::Known {
                    quantity: decimal_quantity(quantity)?,
                    source: UsageQuantitySource::ProviderReported,
                },
                SimulationQuantityValue::Unknown {} => UsageQuantityValue::Unknown {
                    reason: UsageUnknownReason::NotObserved,
                },
            };
            values.insert(quantity.key, value);
        }
        // Omitted billable selectors mean no use. The aggregate input remains
        // absent so the calculator can derive its basis from cache partitions.
        for item in std::iter::once(&profile.base)
            .chain(&profile.tiers)
            .flat_map(|band| &band.items)
        {
            if let PriceSelectorV2::Usage { key } = item.selector {
                if key != TOKEN_INPUT_TOTAL {
                    values.entry(key).or_insert(UsageQuantityValue::Known {
                        quantity: 0,
                        source: UsageQuantitySource::ProviderReported,
                    });
                }
            }
        }
        // An entirely omitted input is explicitly zero, rather than an unknown tier basis.
        if profile.tier_mode == crate::cost::rate_card::v4::TierModeV4::InputTotalTokens
            && !values.keys().any(|key| {
                key.measure == TOKEN_INPUT_TOTAL.measure
                    && key.direction == TOKEN_INPUT_TOTAL.direction
                    && key.modality == TOKEN_INPUT_TOTAL.modality
                    && key.purpose == TOKEN_INPUT_TOTAL.purpose
            })
        {
            values.insert(
                TOKEN_INPUT_TOTAL,
                UsageQuantityValue::Known {
                    quantity: 0,
                    source: UsageQuantitySource::ProviderReported,
                },
            );
        }
        Ok(values
            .into_iter()
            .map(|(key, value)| UsageQuantity {
                key,
                value,
                accounting_role: if key == TOKEN_INPUT_TOTAL {
                    UsageAccountingRole::Detail
                } else {
                    UsageAccountingRole::Chargeable
                },
            })
            .collect())
    }

    /// Native V5 hypothetical usage. All modalities participate in the input
    /// tier basis; provider totals and cache aggregates never become extra charges.
    pub fn normalized_quantities_v5(
        &self,
        scene: BillingScene,
        profile: &crate::cost::rate_card::v5::PriceProfileV5,
    ) -> Result<Vec<UsageQuantity>, SimulationUsageError> {
        self.validate(scene)?;
        let mut values = BTreeMap::new();
        for quantity in &self.quantities {
            let value = match &quantity.value {
                SimulationQuantityValue::Known { quantity } => UsageQuantityValue::Known {
                    quantity: decimal_quantity(quantity)?,
                    source: UsageQuantitySource::ProviderReported,
                },
                SimulationQuantityValue::Unknown {} => UsageQuantityValue::Unknown {
                    reason: UsageUnknownReason::NotObserved,
                },
            };
            values.insert(quantity.key, value);
        }
        // Omitted billable selectors mean no use. The aggregate input remains
        // absent so the calculator can derive its basis from cache partitions.
        for item in std::iter::once(&profile.base)
            .chain(&profile.tiers)
            .flat_map(|band| &band.items)
        {
            if let PriceSelectorV2::Usage { key } = item.selector {
                if key != TOKEN_INPUT_TOTAL {
                    values.entry(key).or_insert(UsageQuantityValue::Known {
                        quantity: 0,
                        source: UsageQuantitySource::ProviderReported,
                    });
                }
            }
        }
        // An entirely omitted input is explicitly zero, rather than an unknown tier basis.
        if profile.tier_mode == crate::cost::rate_card::v5::TierModeV5::InputTotalTokens
            && !values.keys().any(|key| {
                key.measure == TOKEN_INPUT_TOTAL.measure
                    && key.direction == TOKEN_INPUT_TOTAL.direction
                    && key.purpose == TOKEN_INPUT_TOTAL.purpose
            })
        {
            values.insert(
                TOKEN_INPUT_TOTAL,
                UsageQuantityValue::Known {
                    quantity: 0,
                    source: UsageQuantitySource::ProviderReported,
                },
            );
        }
        Ok(values
            .into_iter()
            .map(|(key, value)| UsageQuantity {
                key,
                value,
                accounting_role: if key.purpose == crate::usage::v2::UsagePurpose::ProviderTotal {
                    UsageAccountingRole::ReconciliationTotal
                } else if key.cache == crate::usage::v2::UsageCache::Aggregate {
                    UsageAccountingRole::Detail
                } else {
                    UsageAccountingRole::Chargeable
                },
            })
            .collect())
    }

    pub fn image_specs(&self) -> Result<Vec<Option<ImageSpec>>, SimulationUsageError> {
        self.images
            .iter()
            .map(|spec| {
                spec.as_ref()
                    .map(|spec| {
                        // A supplied specification is an assumption for this hypothetical
                        // success. This source is never written into production evidence.
                        let source = ImageSpecSource::ContractGuaranteed;
                        let label = |value: &crate::cost::rate_card::v2::SpecLabelV2| {
                            crate::cost::rate_card::v2::SpecLabelV2::new(
                                value.namespace.clone(),
                                value.value.clone(),
                            )
                            .map_err(|_| SimulationUsageError::InvalidImage)?;
                            NamespacedImageSpecValue::new(
                                value.namespace.clone(),
                                value.value.clone(),
                                source,
                            )
                            .map_err(|_| SimulationUsageError::InvalidImage)
                        };
                        let image = ImageSpec {
                            width: spec.width.map(|value| ImageSpecValue { value, source }),
                            height: spec.height.map(|value| ImageSpecValue { value, source }),
                            resolution_tier: spec
                                .resolution_tier
                                .as_ref()
                                .map(label)
                                .transpose()?,
                            quality: spec.quality.as_ref().map(label).transpose()?,
                        };
                        image
                            .validate()
                            .map_err(|_| SimulationUsageError::InvalidImage)?;
                        Ok(image)
                    })
                    .transpose()
            })
            .collect()
    }
}

fn decimal_quantity(value: &str) -> Result<u64, SimulationUsageError> {
    if value.is_empty() || value.len() > 19 || !value.bytes().all(|c| c.is_ascii_digit()) {
        return Err(SimulationUsageError::InvalidQuantity);
    }
    value
        .parse::<i64>()
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .ok_or(SimulationUsageError::InvalidQuantity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::v2::TOKEN_INPUT_STANDARD;
    use serde_json::json;

    #[test]
    fn simulation_quantities_are_bounded_exact_strings_with_explicit_unknown_and_unique_keys() {
        for (quantity, valid) in [
            ("0", true),
            ("9223372036854775807", true),
            ("9223372036854775808", false),
            ("-1", false),
            ("1.5", false),
            ("+1", false),
            ("1e3", false),
            (" 1", false),
            ("", false),
        ] {
            let usage = SimulationUsage {
                quantities: vec![SimulationQuantity {
                    key: TOKEN_INPUT_STANDARD,
                    value: SimulationQuantityValue::Known {
                        quantity: quantity.into(),
                    },
                }],
                images: vec![],
            };
            assert_eq!(
                usage.validate(BillingScene::Conversation).is_ok(),
                valid,
                "{quantity}"
            );
        }
        let unknown = SimulationQuantity {
            key: TOKEN_INPUT_STANDARD,
            value: SimulationQuantityValue::Unknown {},
        };
        assert!(
            SimulationUsage {
                quantities: vec![unknown.clone(), unknown.clone()],
                images: vec![]
            }
            .validate(BillingScene::Conversation)
            .is_err()
        );
        assert_eq!(
            SimulationUsage {
                quantities: vec![unknown; 33],
                images: vec![]
            }
            .validate(BillingScene::Conversation)
            .unwrap_err(),
            SimulationUsageError::Limit
        );
        assert_eq!(
            SimulationUsage {
                quantities: vec![],
                images: vec![None; 33]
            }
            .validate(BillingScene::Conversation)
            .unwrap_err(),
            SimulationUsageError::Limit
        );
        assert!(
            serde_json::from_value::<SimulationQuantityValue>(
                json!({"state":"KNOWN","quantity":1})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<SimulationQuantityValue>(
                json!({"state":"UNKNOWN","quantity":"0"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<SimulationUsage>(json!({"wallet_debit_enabled":true}))
                .is_err()
        );
    }

    #[test]
    fn image_assumptions_validate_dimensions_and_namespaces_without_persisted_identity() {
        for (spec, valid) in [
            (json!({"width":1024,"height":1024}), true),
            (json!({"width":0,"height":1024}), false),
            (json!({"width":1024}), false),
            (json!({"quality":{"namespace":" ","value":"high"}}), false),
            (
                json!({"quality":{"namespace":"openai","value":"high"}}),
                true,
            ),
        ] {
            let usage: SimulationUsage = serde_json::from_value(json!({"images":[spec]})).unwrap();
            assert_eq!(usage.validate(BillingScene::ImageGeneration).is_ok(), valid);
            assert!(usage.validate(BillingScene::Embedding).is_err());
        }
    }
}

#[cfg(test)]
mod v5_tests {
    use super::*;
    use crate::{
        cost::{
            price_calculation::v5::{InputTotalV5, resolve_input_total},
            rate_card::v5::*,
        },
        usage::v2::*,
    };
    fn profile() -> PriceProfileV5 {
        PriceProfileV5 {
            tier_mode: TierModeV5::InputTotalTokens,
            base: PriceBandV5 {
                min_basis_quantity: 0,
                items: vec![PriceItemV5 {
                    selector: PriceSelectorV2::Usage {
                        key: TOKEN_INPUT_STANDARD,
                    },
                    unit_price: UnitPriceV5::Flat {
                        amount_picos: 1_000_000,
                    },
                    charge_trigger: None,
                }],
            },
            tiers: vec![],
        }
    }
    #[test]
    fn simulation_v5_keeps_nontext_input_and_unknown_basis_without_inventing_a_total_zero() {
        let image = UsageQuantityKey {
            modality: UsageModality::Image,
            ..TOKEN_INPUT_STANDARD
        };
        for (value, expected) in [
            (
                SimulationQuantityValue::Known {
                    quantity: "4".into(),
                },
                InputTotalV5::Known(4),
            ),
            (SimulationQuantityValue::Unknown {}, InputTotalV5::Unknown),
        ] {
            let input = SimulationUsage {
                quantities: vec![SimulationQuantity { key: image, value }],
                images: vec![],
            };
            let quantities = input
                .normalized_quantities_v5(BillingScene::Conversation, &profile())
                .unwrap();
            assert_eq!(resolve_input_total(&quantities), expected);
            assert!(!quantities.iter().any(|q| q.key == TOKEN_INPUT_TOTAL));
        }
    }
    #[test]
    fn simulation_v5_marks_aggregate_and_provider_totals_without_charging_them() {
        let all = UsageQuantityKey {
            modality: UsageModality::All,
            ..TOKEN_INPUT_TOTAL
        };
        let provider = UsageQuantityKey {
            purpose: UsagePurpose::ProviderTotal,
            ..all
        };
        let input = SimulationUsage {
            quantities: vec![
                SimulationQuantity {
                    key: all,
                    value: SimulationQuantityValue::Known {
                        quantity: "4".into(),
                    },
                },
                SimulationQuantity {
                    key: provider,
                    value: SimulationQuantityValue::Known {
                        quantity: "4".into(),
                    },
                },
            ],
            images: vec![],
        };
        let q = input
            .normalized_quantities_v5(BillingScene::Conversation, &profile())
            .unwrap();
        assert_eq!(
            q.iter().find(|q| q.key == all).unwrap().accounting_role,
            UsageAccountingRole::Detail
        );
        assert_eq!(
            q.iter()
                .find(|q| q.key == provider)
                .unwrap()
                .accounting_role,
            UsageAccountingRole::ReconciliationTotal
        );
        assert_eq!(resolve_input_total(&q), InputTotalV5::Known(4));
        let empty = SimulationUsage::default()
            .normalized_quantities_v5(BillingScene::Conversation, &profile())
            .unwrap();
        assert_eq!(resolve_input_total(&empty), InputTotalV5::Known(0));
    }
}
