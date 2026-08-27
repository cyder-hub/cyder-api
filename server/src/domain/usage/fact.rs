use serde::{Deserialize, Serialize};

use super::{
    UsageBillability, UsageDetail, UsageDetailValues, UsageDomainError, UsageEvidenceSource,
    UsageField, UsageMeter, UsageMeterValues, UsageObservation, UsageObservationIssue,
    UsageProducerProfile, UsageValue, checked_sum,
};

pub(super) const USAGE_FACT_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageCompleteness {
    Complete,
    Partial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsageFinality {
    Final,
    NonFinal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UsageFact {
    schema_version: u16,
    billability: UsageBillability,
    completeness: UsageCompleteness,
    finality: UsageFinality,
    meters: UsageMeterValues,
    details: UsageDetailValues,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenUsage {
    pub fact: UsageFact,
    pub issues: Vec<UsageObservationIssue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UsageDerivedTotals {
    pub total_input_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub known_token_lower_bound: i64,
    pub token_usage_gap: bool,
}

impl UsageFact {
    pub fn restore(
        schema_version: u16,
        profile: UsageProducerProfile,
        billability: UsageBillability,
        completeness: UsageCompleteness,
        finality: UsageFinality,
        meters: [(UsageMeter, UsageValue); 7],
        details: [(UsageDetail, UsageValue); 3],
    ) -> Result<Self, UsageDomainError> {
        if schema_version != USAGE_FACT_SCHEMA_VERSION {
            return Err(UsageDomainError::UnsupportedSchemaVersion(schema_version));
        }
        if billability != profile.billability() {
            return Err(UsageDomainError::BillabilityMismatch);
        }

        let mut observation = UsageObservation::dispatched(profile);
        for (meter, value) in meters {
            restore_value(
                &mut observation,
                UsageField::Meter(meter),
                value,
                profile.is_meter_applicable(meter),
            )?;
        }
        for (detail, value) in details {
            restore_value(
                &mut observation,
                UsageField::Detail(detail),
                value,
                profile.is_detail_applicable(detail),
            )?;
        }
        let restored = Self::freeze(observation, finality)?.fact;
        if restored.completeness != completeness {
            return Err(UsageDomainError::CompletenessMismatch);
        }
        Ok(restored)
    }

    pub fn freeze(
        observation: UsageObservation,
        finality: UsageFinality,
    ) -> Result<FrozenUsage, UsageDomainError> {
        let (profile, meters, details, issues) = observation.into_parts();
        validate_request_count(&meters)?;
        validate_detail_parents(&meters, &details)?;

        let completeness = if UsageMeter::ALL
            .into_iter()
            .all(|meter| meters.get(meter) != UsageValue::Unavailable)
            && UsageDetail::ALL
                .into_iter()
                .all(|detail| details.get(detail) != UsageValue::Unavailable)
        {
            UsageCompleteness::Complete
        } else {
            UsageCompleteness::Partial
        };

        Ok(FrozenUsage {
            fact: Self {
                schema_version: USAGE_FACT_SCHEMA_VERSION,
                billability: profile.billability(),
                completeness,
                finality,
                meters,
                details,
            },
            issues,
        })
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn billability(&self) -> UsageBillability {
        self.billability
    }

    pub const fn completeness(&self) -> UsageCompleteness {
        self.completeness
    }

    pub const fn finality(&self) -> UsageFinality {
        self.finality
    }

    pub const fn meters(&self) -> &UsageMeterValues {
        &self.meters
    }

    pub const fn details(&self) -> &UsageDetailValues {
        &self.details
    }

    /// Revalidates a frozen fact against the immutable wire/operation profile
    /// carried by its RequestRecord. This is used at Evidence admission and DB
    /// reconstruction boundaries so applicability cannot drift independently.
    pub fn validate_for_profile(
        &self,
        profile: UsageProducerProfile,
    ) -> Result<(), UsageDomainError> {
        let restored = Self::restore(
            self.schema_version,
            profile,
            self.billability,
            self.completeness,
            self.finality,
            UsageMeter::ALL.map(|meter| (meter, self.meters.get(meter))),
            UsageDetail::ALL.map(|detail| (detail, self.details.get(detail))),
        )?;
        if restored != *self {
            return Err(UsageDomainError::CompletenessMismatch);
        }
        Ok(())
    }

    pub fn derived_totals(&self) -> Result<UsageDerivedTotals, UsageDomainError> {
        let total_input_tokens = complete_total(&self.meters, UsageMeter::INPUT_TOKEN_METERS)?;
        let total_tokens = complete_total(&self.meters, UsageMeter::TOKEN_METERS)?;
        let known_token_lower_bound =
            checked_sum(UsageMeter::TOKEN_METERS.into_iter().filter_map(|meter| {
                match self.meters.get(meter) {
                    UsageValue::Known { quantity, .. } => Some(quantity),
                    UsageValue::NotApplicable | UsageValue::Unavailable => None,
                }
            }))?
            .get();
        let has_applicable_token_meter = UsageMeter::TOKEN_METERS
            .into_iter()
            .any(|meter| self.meters.get(meter).is_applicable());
        let has_unknown_token_meter = UsageMeter::TOKEN_METERS
            .into_iter()
            .any(|meter| self.meters.get(meter) == UsageValue::Unavailable);

        Ok(UsageDerivedTotals {
            total_input_tokens,
            total_tokens,
            known_token_lower_bound,
            token_usage_gap: has_applicable_token_meter
                && (has_unknown_token_meter || self.finality == UsageFinality::NonFinal),
        })
    }
}

fn restore_value(
    observation: &mut UsageObservation,
    field: UsageField,
    value: UsageValue,
    applicable: bool,
) -> Result<(), UsageDomainError> {
    if value.is_applicable() != applicable {
        return Err(UsageDomainError::PersistedApplicabilityMismatch(field));
    }
    if let UsageValue::Known { quantity, source } = value {
        match field {
            UsageField::Meter(meter) => {
                observation.observe_meter(meter, quantity.get(), source)?;
            }
            UsageField::Detail(detail) => {
                observation.observe_detail(detail, quantity.get(), source)?;
            }
        }
    }
    Ok(())
}

fn complete_total<const N: usize>(
    meters: &UsageMeterValues,
    selected: [UsageMeter; N],
) -> Result<Option<i64>, UsageDomainError> {
    let mut applicable = false;
    let mut quantities = Vec::with_capacity(N);
    for meter in selected {
        match meters.get(meter) {
            UsageValue::NotApplicable => {}
            UsageValue::Unavailable => return Ok(None),
            UsageValue::Known { quantity, .. } => {
                applicable = true;
                quantities.push(quantity);
            }
        }
    }
    if !applicable {
        return Ok(None);
    }
    checked_sum(quantities).map(|quantity| Some(quantity.get()))
}

fn validate_request_count(meters: &UsageMeterValues) -> Result<(), UsageDomainError> {
    match meters.get(UsageMeter::RequestCount) {
        UsageValue::Known {
            quantity,
            source: UsageEvidenceSource::DerivedExact,
        } if quantity.get() == 1 => Ok(()),
        _ => Err(UsageDomainError::InvalidRequestCount),
    }
}

fn validate_detail_parents(
    meters: &UsageMeterValues,
    details: &UsageDetailValues,
) -> Result<(), UsageDomainError> {
    validate_detail_parent(
        details.get(UsageDetail::ReasoningOutputTokens),
        meters.get(UsageMeter::TokenOutput).quantity(),
        UsageDetail::ReasoningOutputTokens,
    )?;
    validate_detail_parent(
        details.get(UsageDetail::ImageOutputTokens),
        meters.get(UsageMeter::TokenOutput).quantity(),
        UsageDetail::ImageOutputTokens,
    )?;
    validate_detail_parent(
        details.get(UsageDetail::ImageInputTokens),
        complete_total(meters, UsageMeter::INPUT_TOKEN_METERS)?,
        UsageDetail::ImageInputTokens,
    )
}

fn validate_detail_parent(
    detail: UsageValue,
    parent_quantity: Option<i64>,
    detail_kind: UsageDetail,
) -> Result<(), UsageDomainError> {
    if let (Some(detail_quantity), Some(parent_quantity)) = (detail.quantity(), parent_quantity)
        && detail_quantity > parent_quantity
    {
        return Err(UsageDomainError::DetailExceedsParent {
            detail: detail_kind,
            detail_quantity,
            parent_quantity,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::domain::usage::{
        DETAIL_REGISTRY, RATING_METER_REGISTRY, UsageField, UsageFieldSet, UsageIssueReason,
        UsageOperation, UsageProducerProfile, UsageQuantity, UsageRatingRole, checked_difference,
    };

    fn complete_openai_embedding() -> UsageObservation {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiEmbedding);
        observation
            .observe_meter(
                UsageMeter::TokenUncachedInput,
                0,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        observation
            .observe_meter(
                UsageMeter::ImageInputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            )
            .unwrap();
        observation
    }

    #[test]
    fn registry_is_closed_stable_and_separates_rating_from_details() {
        assert_eq!(RATING_METER_REGISTRY.len(), 7);
        assert_eq!(DETAIL_REGISTRY.len(), 3);
        assert_eq!(
            RATING_METER_REGISTRY.map(|entry| entry.key),
            [
                "token.uncached_input",
                "token.cache_write",
                "token.cache_read",
                "token.output",
                "request.count",
                "image.input_count",
                "image.output_count",
            ]
        );
        assert!(
            RATING_METER_REGISTRY
                .iter()
                .all(|entry| entry.rating_role == UsageRatingRole::RatingMeter)
        );
        assert!(
            DETAIL_REGISTRY
                .iter()
                .all(|entry| entry.rating_role == UsageRatingRole::NonAdditiveDetail)
        );
        assert!("total_tokens".parse::<UsageMeter>().is_err());
        assert!("custom.meter".parse::<UsageMeter>().is_err());
        assert!("audio_tokens".parse::<UsageDetail>().is_err());
        assert!(serde_json::from_str::<UsageMeter>("\"custom.meter\"").is_err());
        assert!(serde_json::from_value::<UsageFieldSet>(json!(1_u16 << 15)).is_err());
    }

    #[test]
    fn usage_value_distinguishes_not_applicable_unknown_and_known_zero() {
        let not_applicable = UsageValue::NotApplicable;
        let unavailable = UsageValue::Unavailable;
        let known_zero = UsageValue::known(0, UsageEvidenceSource::ProviderReported).unwrap();

        assert_eq!(serde_json::to_value(not_applicable).unwrap(), json!(null));
        assert_eq!(
            serde_json::to_value(unavailable).unwrap(),
            json!({"quantity": null, "source": "UNAVAILABLE"})
        );
        assert_eq!(
            serde_json::to_value(known_zero).unwrap(),
            json!({"quantity": 0, "source": "PROVIDER_REPORTED"})
        );
        assert_eq!(
            serde_json::from_value::<UsageValue>(json!(null)).unwrap(),
            not_applicable
        );
        assert!(
            serde_json::from_value::<UsageValue>(json!({"quantity": 0, "source": "UNAVAILABLE"}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<UsageValue>(
                json!({"quantity": null, "source": "DERIVED_EXACT"})
            )
            .is_err()
        );
        assert!(UsageValue::known(-1, UsageEvidenceSource::ProviderReported).is_err());
    }

    #[test]
    fn completeness_and_finality_are_orthogonal() {
        let complete_final = UsageFact::freeze(complete_openai_embedding(), UsageFinality::Final)
            .unwrap()
            .fact;
        let complete_non_final =
            UsageFact::freeze(complete_openai_embedding(), UsageFinality::NonFinal)
                .unwrap()
                .fact;
        let partial_final = UsageFact::freeze(
            UsageObservation::dispatched(UsageProducerProfile::OpenAiEmbedding),
            UsageFinality::Final,
        )
        .unwrap()
        .fact;
        let partial_non_final = UsageFact::freeze(
            UsageObservation::dispatched(UsageProducerProfile::OpenAiEmbedding),
            UsageFinality::NonFinal,
        )
        .unwrap()
        .fact;

        assert_eq!(complete_final.completeness(), UsageCompleteness::Complete);
        assert_eq!(complete_final.finality(), UsageFinality::Final);
        assert_eq!(
            complete_non_final.completeness(),
            UsageCompleteness::Complete
        );
        assert_eq!(complete_non_final.finality(), UsageFinality::NonFinal);
        assert_eq!(partial_final.completeness(), UsageCompleteness::Partial);
        assert_eq!(partial_final.finality(), UsageFinality::Final);
        assert_eq!(partial_non_final.completeness(), UsageCompleteness::Partial);
        assert_eq!(partial_non_final.finality(), UsageFinality::NonFinal);
    }

    #[test]
    fn checked_arithmetic_preserves_i64_boundaries() {
        assert_eq!(
            checked_sum([UsageQuantity::new(i64::MAX).unwrap()])
                .unwrap()
                .get(),
            i64::MAX
        );
        assert_eq!(
            checked_sum([
                UsageQuantity::new(i64::MAX).unwrap(),
                UsageQuantity::new(1).unwrap(),
            ]),
            Err(UsageDomainError::ArithmeticOverflow)
        );
        assert_eq!(
            checked_difference(
                UsageQuantity::new(10).unwrap(),
                [
                    UsageQuantity::new(3).unwrap(),
                    UsageQuantity::new(2).unwrap()
                ],
            )
            .unwrap()
            .get(),
            5
        );
        assert_eq!(
            checked_difference(
                UsageQuantity::new(4).unwrap(),
                [UsageQuantity::new(5).unwrap()],
            ),
            Err(UsageDomainError::ComponentsExceedTotal {
                total: 4,
                components: 5,
            })
        );
    }

    #[test]
    fn non_additive_details_do_not_increase_token_totals() {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::GeminiGeneration);
        for (meter, quantity) in [
            (UsageMeter::TokenUncachedInput, 10),
            (UsageMeter::TokenCacheRead, 2),
            (UsageMeter::TokenOutput, 8),
        ] {
            observation
                .observe_meter(meter, quantity, UsageEvidenceSource::ProviderReported)
                .unwrap();
        }
        observation
            .observe_meter(
                UsageMeter::ImageInputCount,
                1,
                UsageEvidenceSource::DerivedExact,
            )
            .unwrap();
        observation
            .observe_meter(
                UsageMeter::ImageOutputCount,
                1,
                UsageEvidenceSource::DerivedExact,
            )
            .unwrap();
        for (detail, quantity) in [
            (UsageDetail::ReasoningOutputTokens, 3),
            (UsageDetail::ImageInputTokens, 4),
            (UsageDetail::ImageOutputTokens, 2),
        ] {
            observation
                .observe_detail(detail, quantity, UsageEvidenceSource::ProviderReported)
                .unwrap();
        }

        let fact = UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact;
        assert_eq!(
            fact.derived_totals().unwrap(),
            UsageDerivedTotals {
                total_input_tokens: Some(12),
                total_tokens: Some(20),
                known_token_lower_bound: 20,
                token_usage_gap: false,
            }
        );
    }

    #[test]
    fn parent_detail_cannot_exceed_canonical_parent() {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        observation
            .observe_meter(
                UsageMeter::TokenOutput,
                2,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        observation
            .observe_detail(
                UsageDetail::ReasoningOutputTokens,
                3,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();

        assert!(matches!(
            UsageFact::freeze(observation, UsageFinality::Final),
            Err(UsageDomainError::DetailExceedsParent {
                detail: UsageDetail::ReasoningOutputTokens,
                ..
            })
        ));
    }

    #[test]
    fn profiles_freeze_operation_applicability_and_billability() {
        let count_tokens = UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens);
        assert_eq!(
            count_tokens.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::NotApplicable
        );
        assert_eq!(
            count_tokens.meters().get(UsageMeter::RequestCount),
            UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap()
        );
        assert_eq!(
            UsageFact::freeze(count_tokens, UsageFinality::Final)
                .unwrap()
                .fact
                .billability(),
            UsageBillability::NotBillable
        );
        assert!(
            UsageProducerProfile::for_request(
                crate::schema::enum_def::UpstreamProtocol::Openai,
                crate::schema::enum_def::RequestOperation::CountTokens,
            )
            .is_err()
        );
        assert!(
            UsageOperation::try_from(crate::schema::enum_def::RequestOperation::ModelsList)
                .is_err()
        );
    }

    #[test]
    fn observation_rejects_not_applicable_and_conflicting_values() {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiEmbedding);
        assert!(matches!(
            observation.observe_meter(
                UsageMeter::TokenOutput,
                1,
                UsageEvidenceSource::ProviderReported,
            ),
            Err(UsageDomainError::NotApplicable(_))
        ));
        observation
            .observe_meter(
                UsageMeter::TokenUncachedInput,
                1,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        assert!(matches!(
            observation.observe_meter(
                UsageMeter::TokenUncachedInput,
                2,
                UsageEvidenceSource::ProviderReported,
            ),
            Err(UsageDomainError::ObservationConflict { .. })
        ));
    }

    #[test]
    fn degradation_groups_equal_reasons_in_a_fixed_field_mask() {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::GeminiGeneration);
        observation
            .degrade(
                UsageField::Meter(UsageMeter::TokenOutput),
                UsageIssueReason::MalformedValue,
            )
            .unwrap();
        observation
            .degrade(
                UsageField::Detail(UsageDetail::ReasoningOutputTokens),
                UsageIssueReason::MalformedValue,
            )
            .unwrap();

        assert_eq!(observation.issues().len(), 1);
        assert_eq!(
            observation.issues()[0].affected_fields,
            UsageFieldSet::from_fields([
                UsageField::Meter(UsageMeter::TokenOutput),
                UsageField::Detail(UsageDetail::ReasoningOutputTokens),
            ])
        );
    }

    #[test]
    fn partial_and_non_final_token_gap_uses_only_additive_meters() {
        let partial = UsageFact::freeze(
            UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration),
            UsageFinality::Final,
        )
        .unwrap()
        .fact;
        assert!(partial.derived_totals().unwrap().token_usage_gap);

        let complete_non_final =
            UsageFact::freeze(complete_openai_embedding(), UsageFinality::NonFinal)
                .unwrap()
                .fact;
        assert!(complete_non_final.derived_totals().unwrap().token_usage_gap);

        let count_tokens = UsageFact::freeze(
            UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens),
            UsageFinality::NonFinal,
        )
        .unwrap()
        .fact;
        assert!(!count_tokens.derived_totals().unwrap().token_usage_gap);
    }
}
