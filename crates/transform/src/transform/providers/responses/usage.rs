use serde_json::{Map, Value};

use crate::wire_usage::{
    WireDetail, WireEvidenceSource, WireField, WireIssueReason, WireMeter, WireUsageError,
    WireUsageObservation, WireUsageProfile,
};

const TOKEN_FIELDS: [WireField; 4] = [
    WireField::Meter(WireMeter::TokenUncachedInput),
    WireField::Meter(WireMeter::TokenCacheRead),
    WireField::Meter(WireMeter::TokenOutput),
    WireField::Detail(WireDetail::ReasoningOutputTokens),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireQuantity {
    Known(i64),
    Missing,
    Malformed,
    Overflow,
}

impl WireQuantity {
    const fn issue_reason(self) -> Option<WireIssueReason> {
        match self {
            Self::Known(_) => None,
            Self::Missing => Some(WireIssueReason::ExpectedFieldMissing),
            Self::Malformed => Some(WireIssueReason::MalformedValue),
            Self::Overflow => Some(WireIssueReason::ArithmeticOverflow),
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
) -> Result<Option<WireUsageObservation>, WireUsageError> {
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
                WireIssueReason::ExpectedFieldMissing,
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
            WireIssueReason::MalformedValue,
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
    observe_direct_meter(&mut observation, WireMeter::TokenOutput, output)?;
    observe_direct_detail(
        &mut observation,
        WireDetail::ReasoningOutputTokens,
        reasoning,
    )?;

    if let (WireQuantity::Known(output), WireQuantity::Known(reasoning)) = (output, reasoning)
        && reasoning > output
    {
        degrade_fields(
            &mut observation,
            [
                WireField::Meter(WireMeter::TokenOutput),
                WireField::Detail(WireDetail::ReasoningOutputTokens),
            ],
            WireIssueReason::ComponentConflict,
        )?;
    }

    match (input, output, total) {
        (WireQuantity::Known(input), WireQuantity::Known(output), WireQuantity::Known(total)) => {
            match input.checked_add(output) {
                Some(components) if components == total => {}
                Some(_) => degrade_fields(
                    &mut observation,
                    TOKEN_FIELDS,
                    WireIssueReason::ComponentConflict,
                )?,
                None => degrade_fields(
                    &mut observation,
                    TOKEN_FIELDS,
                    WireIssueReason::ArithmeticOverflow,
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

pub fn observe_responses_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(body) => observe_responses_usage(&body, usage_required),
        Err(_) if usage_required => {
            let mut observation = responses_observation();
            degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                WireIssueReason::MalformedValue,
            )?;
            Ok(Some(observation))
        }
        Err(_) => Ok(None),
    }
}

fn responses_observation() -> WireUsageObservation {
    WireUsageObservation::dispatched(WireUsageProfile::ResponsesConversation)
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
    observation: &mut WireUsageObservation,
    input: WireQuantity,
    cached: WireQuantity,
) -> Result<(), WireUsageError> {
    if let WireQuantity::Known(cached) = cached {
        observation.observe_meter(
            WireMeter::TokenCacheRead,
            cached,
            WireEvidenceSource::ProviderReported,
        )?;
    } else {
        degrade_fields(
            observation,
            [
                WireField::Meter(WireMeter::TokenCacheRead),
                WireField::Meter(WireMeter::TokenUncachedInput),
            ],
            cached
                .issue_reason()
                .expect("non-known cached quantity must carry a controlled reason"),
        )?;
    }

    match (input, cached) {
        (WireQuantity::Known(input), WireQuantity::Known(cached)) if cached <= input => {
            observation.observe_meter(
                WireMeter::TokenUncachedInput,
                input - cached,
                WireEvidenceSource::DerivedExact,
            )?;
        }
        (WireQuantity::Known(_), WireQuantity::Known(_)) => degrade_fields(
            observation,
            [
                WireField::Meter(WireMeter::TokenUncachedInput),
                WireField::Meter(WireMeter::TokenCacheRead),
            ],
            WireIssueReason::ComponentConflict,
        )?,
        (WireQuantity::Known(_), _) => {}
        (other, _) => observation.degrade(
            WireField::Meter(WireMeter::TokenUncachedInput),
            other
                .issue_reason()
                .expect("non-known input quantity must carry a controlled reason"),
        )?,
    }
    Ok(())
}

fn observe_direct_meter(
    observation: &mut WireUsageObservation,
    meter: WireMeter,
    quantity: WireQuantity,
) -> Result<(), WireUsageError> {
    match quantity {
        WireQuantity::Known(quantity) => {
            observation.observe_meter(meter, quantity, WireEvidenceSource::ProviderReported)
        }
        other => observation.degrade(
            WireField::Meter(meter),
            other
                .issue_reason()
                .expect("non-known meter quantity must carry a controlled reason"),
        ),
    }
}

fn observe_direct_detail(
    observation: &mut WireUsageObservation,
    detail: WireDetail,
    quantity: WireQuantity,
) -> Result<(), WireUsageError> {
    match quantity {
        WireQuantity::Known(quantity) => {
            observation.observe_detail(detail, quantity, WireEvidenceSource::ProviderReported)
        }
        other => observation.degrade(
            WireField::Detail(detail),
            other
                .issue_reason()
                .expect("non-known detail quantity must carry a controlled reason"),
        ),
    }
}

fn degrade_fields(
    observation: &mut WireUsageObservation,
    fields: impl IntoIterator<Item = WireField>,
    reason: WireIssueReason,
) -> Result<(), WireUsageError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::wire_usage::{WireFieldSet, WireValue};

    fn observation(body: Value) -> WireUsageObservation {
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
                observed.meters().get(WireMeter::TokenUncachedInput),
                WireValue::known(7, WireEvidenceSource::DerivedExact).unwrap(),
            );
            assert_eq!(
                observed.meters().get(WireMeter::TokenCacheRead),
                WireValue::known(3, WireEvidenceSource::ProviderReported).unwrap(),
            );
            assert_eq!(
                observed.meters().get(WireMeter::TokenOutput),
                WireValue::known(5, WireEvidenceSource::ProviderReported).unwrap(),
            );
            assert_eq!(
                observed.details().get(WireDetail::ReasoningOutputTokens),
                WireValue::known(2, WireEvidenceSource::ProviderReported).unwrap(),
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
            zero.meters().get(WireMeter::TokenUncachedInput),
            WireValue::known(0, WireEvidenceSource::DerivedExact).unwrap(),
        );

        let missing = observation(json!({"usage": {
            "input_tokens": 10, "output_tokens": 5, "total_tokens": 15
        }}));
        assert_eq!(
            missing.meters().get(WireMeter::TokenUncachedInput),
            WireValue::Unavailable,
        );
        assert_eq!(
            missing.details().get(WireDetail::ReasoningOutputTokens),
            WireValue::Unavailable,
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
                WireIssueReason::MalformedValue,
            ),
            (
                json!({"usage": {
                    "input_tokens": 9223372036854775808_u64,
                    "output_tokens": 0,
                    "total_tokens": 9223372036854775808_u64,
                    "input_tokens_details": {"cached_tokens": 0},
                    "output_tokens_details": {"reasoning_tokens": 0}
                }}),
                WireIssueReason::ArithmeticOverflow,
            ),
            (
                json!({"usage": {
                    "input_tokens": 3, "output_tokens": 2, "total_tokens": 99,
                    "input_tokens_details": {"cached_tokens": 4},
                    "output_tokens_details": {"reasoning_tokens": 3}
                }}),
                WireIssueReason::ComponentConflict,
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
            WireFieldSet::from_fields(TOKEN_FIELDS),
        );
    }
}
