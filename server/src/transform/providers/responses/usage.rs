use serde_json::{Map, Value};

use crate::domain::usage::{
    UsageDetail, UsageDomainError, UsageEvidenceSource, UsageField, UsageIssueReason, UsageMeter,
    UsageObservation, UsageProducerProfile,
};

const TOKEN_FIELDS: [UsageField; 4] = [
    UsageField::Meter(UsageMeter::TokenUncachedInput),
    UsageField::Meter(UsageMeter::TokenCacheRead),
    UsageField::Meter(UsageMeter::TokenOutput),
    UsageField::Detail(UsageDetail::ReasoningOutputTokens),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireQuantity {
    Known(i64),
    Missing,
    Malformed,
    Overflow,
}

impl WireQuantity {
    const fn issue_reason(self) -> Option<UsageIssueReason> {
        match self {
            Self::Known(_) => None,
            Self::Missing => Some(UsageIssueReason::ExpectedFieldMissing),
            Self::Malformed => Some(UsageIssueReason::MalformedValue),
            Self::Overflow => Some(UsageIssueReason::ArithmeticOverflow),
        }
    }
}

/// Strictly observes a Responses Usage snapshot from either a complete
/// response object, a terminal event's nested `response`, or a standalone
/// `response.usage` event. Status is deliberately not used as a proxy for
/// Usage completeness.
pub(crate) fn observe_responses_usage(
    body: &Value,
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    let usage = body
        .get("usage")
        .or_else(|| {
            body.get("response")
                .and_then(|response| response.get("usage"))
        })
        .filter(|usage| !usage.is_null());
    let Some(usage) = usage else {
        return if usage_required {
            let mut observation = responses_observation();
            degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                UsageIssueReason::ExpectedFieldMissing,
            )?;
            Ok(Some(observation))
        } else {
            Ok(None)
        };
    };
    let Some(usage) = usage.as_object() else {
        let mut observation = responses_observation();
        degrade_fields(
            &mut observation,
            TOKEN_FIELDS,
            UsageIssueReason::MalformedValue,
        )?;
        return Ok(Some(observation));
    };

    let mut observation = responses_observation();
    let input = read_quantity(usage, "input_tokens");
    let output = read_quantity(usage, "output_tokens");
    let total = read_quantity(usage, "total_tokens");
    let cached = read_nested_quantity(usage, "input_tokens_details", "cached_tokens");
    let reasoning = read_nested_quantity(usage, "output_tokens_details", "reasoning_tokens");

    observe_input_split(&mut observation, input, cached)?;
    observe_direct_meter(&mut observation, UsageMeter::TokenOutput, output)?;
    observe_direct_detail(
        &mut observation,
        UsageDetail::ReasoningOutputTokens,
        reasoning,
    )?;

    if let (WireQuantity::Known(output), WireQuantity::Known(reasoning)) = (output, reasoning)
        && reasoning > output
    {
        degrade_fields(
            &mut observation,
            [
                UsageField::Meter(UsageMeter::TokenOutput),
                UsageField::Detail(UsageDetail::ReasoningOutputTokens),
            ],
            UsageIssueReason::ComponentConflict,
        )?;
    }

    match (input, output, total) {
        (WireQuantity::Known(input), WireQuantity::Known(output), WireQuantity::Known(total)) => {
            match input.checked_add(output) {
                Some(components) if components == total => {}
                Some(_) => degrade_fields(
                    &mut observation,
                    TOKEN_FIELDS,
                    UsageIssueReason::ComponentConflict,
                )?,
                None => degrade_fields(
                    &mut observation,
                    TOKEN_FIELDS,
                    UsageIssueReason::ArithmeticOverflow,
                )?,
            }
        }
        (_, _, WireQuantity::Known(_)) => {}
        (_, _, other) => degrade_fields(
            &mut observation,
            TOKEN_FIELDS,
            other
                .issue_reason()
                .expect("non-known total must carry a controlled reason"),
        )?,
    }

    Ok(Some(observation))
}

pub(crate) fn observe_responses_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(body) => observe_responses_usage(&body, usage_required),
        Err(_) if usage_required => {
            let mut observation = responses_observation();
            degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                UsageIssueReason::MalformedValue,
            )?;
            Ok(Some(observation))
        }
        Err(_) => Ok(None),
    }
}

fn responses_observation() -> UsageObservation {
    UsageObservation::dispatched(UsageProducerProfile::ResponsesGeneration)
}

fn read_quantity(object: &Map<String, Value>, field: &str) -> WireQuantity {
    let Some(value) = object.get(field) else {
        return WireQuantity::Missing;
    };
    if let Some(value) = value.as_i64() {
        return if value < 0 {
            WireQuantity::Malformed
        } else {
            WireQuantity::Known(value)
        };
    }
    if value.as_u64().is_some() {
        WireQuantity::Overflow
    } else {
        WireQuantity::Malformed
    }
}

fn read_nested_quantity(object: &Map<String, Value>, parent: &str, field: &str) -> WireQuantity {
    let Some(parent) = object.get(parent) else {
        return WireQuantity::Missing;
    };
    let Some(parent) = parent.as_object() else {
        return WireQuantity::Malformed;
    };
    read_quantity(parent, field)
}

fn observe_input_split(
    observation: &mut UsageObservation,
    input: WireQuantity,
    cached: WireQuantity,
) -> Result<(), UsageDomainError> {
    if let WireQuantity::Known(cached) = cached {
        observation.observe_meter(
            UsageMeter::TokenCacheRead,
            cached,
            UsageEvidenceSource::ProviderReported,
        )?;
    } else {
        degrade_fields(
            observation,
            [
                UsageField::Meter(UsageMeter::TokenCacheRead),
                UsageField::Meter(UsageMeter::TokenUncachedInput),
            ],
            cached
                .issue_reason()
                .expect("non-known cached quantity must carry a controlled reason"),
        )?;
    }

    match (input, cached) {
        (WireQuantity::Known(input), WireQuantity::Known(cached)) if cached <= input => {
            observation.observe_meter(
                UsageMeter::TokenUncachedInput,
                input - cached,
                UsageEvidenceSource::DerivedExact,
            )?;
        }
        (WireQuantity::Known(_), WireQuantity::Known(_)) => degrade_fields(
            observation,
            [
                UsageField::Meter(UsageMeter::TokenUncachedInput),
                UsageField::Meter(UsageMeter::TokenCacheRead),
            ],
            UsageIssueReason::ComponentConflict,
        )?,
        (WireQuantity::Known(_), _) => {}
        (other, _) => observation.degrade(
            UsageField::Meter(UsageMeter::TokenUncachedInput),
            other
                .issue_reason()
                .expect("non-known input quantity must carry a controlled reason"),
        )?,
    }
    Ok(())
}

fn observe_direct_meter(
    observation: &mut UsageObservation,
    meter: UsageMeter,
    quantity: WireQuantity,
) -> Result<(), UsageDomainError> {
    match quantity {
        WireQuantity::Known(quantity) => {
            observation.observe_meter(meter, quantity, UsageEvidenceSource::ProviderReported)
        }
        other => observation.degrade(
            UsageField::Meter(meter),
            other
                .issue_reason()
                .expect("non-known meter quantity must carry a controlled reason"),
        ),
    }
}

fn observe_direct_detail(
    observation: &mut UsageObservation,
    detail: UsageDetail,
    quantity: WireQuantity,
) -> Result<(), UsageDomainError> {
    match quantity {
        WireQuantity::Known(quantity) => {
            observation.observe_detail(detail, quantity, UsageEvidenceSource::ProviderReported)
        }
        other => observation.degrade(
            UsageField::Detail(detail),
            other
                .issue_reason()
                .expect("non-known detail quantity must carry a controlled reason"),
        ),
    }
}

fn degrade_fields(
    observation: &mut UsageObservation,
    fields: impl IntoIterator<Item = UsageField>,
    reason: UsageIssueReason,
) -> Result<(), UsageDomainError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::domain::usage::{UsageFieldSet, UsageValue};

    fn observation(body: Value) -> UsageObservation {
        observe_responses_usage(&body, true)
            .unwrap()
            .expect("required Responses Usage must yield an observation")
    }

    #[test]
    fn exact_top_level_and_nested_terminal_usage_map_without_double_counting() {
        for body in [
            json!({"usage": {
                "input_tokens": 10,
                "output_tokens": 5,
                "total_tokens": 15,
                "input_tokens_details": {"cached_tokens": 3},
                "output_tokens_details": {"reasoning_tokens": 2}
            }}),
            json!({"type": "response.failed", "response": {"status": "failed", "usage": {
                "input_tokens": 10,
                "output_tokens": 5,
                "total_tokens": 15,
                "input_tokens_details": {"cached_tokens": 3},
                "output_tokens_details": {"reasoning_tokens": 2}
            }}}),
        ] {
            let observed = observation(body);
            assert_eq!(
                observed.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(7, UsageEvidenceSource::DerivedExact).unwrap(),
            );
            assert_eq!(
                observed.meters().get(UsageMeter::TokenCacheRead),
                UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
            );
            assert_eq!(
                observed.meters().get(UsageMeter::TokenOutput),
                UsageValue::known(5, UsageEvidenceSource::ProviderReported).unwrap(),
            );
            assert_eq!(
                observed.details().get(UsageDetail::ReasoningOutputTokens),
                UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
            );
        }
    }

    #[test]
    fn explicit_zero_is_known_while_missing_details_remain_unavailable() {
        let zero = observation(json!({"usage": {
            "input_tokens": 0, "output_tokens": 0, "total_tokens": 0,
            "input_tokens_details": {"cached_tokens": 0},
            "output_tokens_details": {"reasoning_tokens": 0}
        }}));
        assert_eq!(
            zero.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );

        let missing = observation(json!({"usage": {
            "input_tokens": 10, "output_tokens": 5, "total_tokens": 15
        }}));
        assert_eq!(
            missing.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::Unavailable,
        );
        assert_eq!(
            missing.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::Unavailable,
        );
    }

    #[test]
    fn malformed_overflow_and_component_conflicts_are_controlled() {
        for (body, reason) in [
            (
                json!({"usage": {
                    "input_tokens": -1, "output_tokens": "five", "total_tokens": 5,
                    "input_tokens_details": null,
                    "output_tokens_details": {"reasoning_tokens": 1.5}
                }}),
                UsageIssueReason::MalformedValue,
            ),
            (
                json!({"usage": {
                    "input_tokens": 9223372036854775808_u64,
                    "output_tokens": 0,
                    "total_tokens": 9223372036854775808_u64,
                    "input_tokens_details": {"cached_tokens": 0},
                    "output_tokens_details": {"reasoning_tokens": 0}
                }}),
                UsageIssueReason::ArithmeticOverflow,
            ),
            (
                json!({"usage": {
                    "input_tokens": 3, "output_tokens": 2, "total_tokens": 99,
                    "input_tokens_details": {"cached_tokens": 4},
                    "output_tokens_details": {"reasoning_tokens": 3}
                }}),
                UsageIssueReason::ComponentConflict,
            ),
        ] {
            assert!(
                observation(body)
                    .issues()
                    .iter()
                    .any(|issue| issue.reason == reason)
            );
        }
    }

    #[test]
    fn ordinary_stream_event_does_not_create_missing_usage_until_terminal() {
        assert!(
            observe_responses_usage(&json!({"type": "response.output_text.delta"}), false)
                .unwrap()
                .is_none()
        );
        let terminal = observation(json!({"type": "error"}));
        assert_eq!(
            terminal.issues()[0].affected_fields,
            UsageFieldSet::from_fields(TOKEN_FIELDS),
        );
    }
}
