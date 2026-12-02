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

/// Strictly observes OpenAI Chat Completions Usage from the original upstream
/// wire object. The downstream projection is intentionally not an input.
///
/// During streaming, `usage_required=false` ignores ordinary chunks without a
/// Usage object. The terminal caller retries with `usage_required=true`, which
/// turns an absent final Usage snapshot into controlled missing-field issues.
pub(crate) fn observe_openai_response_usage(
    body: &Value,
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    let Some(usage) = body.get("usage").filter(|usage| !usage.is_null()) else {
        return if usage_required {
            let mut observation = openai_observation();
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
        let mut observation = openai_observation();
        degrade_fields(
            &mut observation,
            TOKEN_FIELDS,
            WireIssueReason::MalformedValue,
        )?;
        return Ok(Some(observation));
    };

    let mut observation = openai_observation();
    let prompt = read_quantity(usage, "prompt_tokens");
    let completion = read_quantity(usage, "completion_tokens");
    let total = read_quantity(usage, "total_tokens");
    let cached = read_nested_quantity(usage, "prompt_tokens_details", "cached_tokens");
    let reasoning = read_nested_quantity(usage, "completion_tokens_details", "reasoning_tokens");

    observe_prompt_split(&mut observation, prompt, cached)?;
    observe_direct_meter(&mut observation, WireMeter::TokenOutput, completion)?;
    observe_direct_detail(
        &mut observation,
        WireDetail::ReasoningOutputTokens,
        reasoning,
    )?;

    if let (WireQuantity::Known(output), WireQuantity::Known(reasoning)) = (completion, reasoning)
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

    match (prompt, completion, total) {
        (
            WireQuantity::Known(prompt),
            WireQuantity::Known(completion),
            WireQuantity::Known(total),
        ) => match prompt.checked_add(completion) {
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
        },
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

pub fn observe_openai_response_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(body) => observe_openai_response_usage(&body, usage_required),
        Err(_) if usage_required => {
            let mut observation = openai_observation();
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

pub fn observe_openai_embedding_usage_bytes(
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    let profile = WireUsageProfile::OpenAiEmbedding;
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return degraded_input_only_observation(profile, WireIssueReason::MalformedValue);
    };
    let Some(usage) = body
        .as_object()
        .and_then(|body| body.get("usage"))
        .and_then(Value::as_object)
    else {
        let reason = if body
            .as_object()
            .and_then(|body| body.get("usage"))
            .is_some()
        {
            WireIssueReason::MalformedValue
        } else {
            WireIssueReason::ExpectedFieldMissing
        };
        return degraded_input_only_observation(profile, reason);
    };

    let prompt = read_quantity(usage, "prompt_tokens");
    let total = read_quantity(usage, "total_tokens");
    let quantity = match (prompt, total) {
        (WireQuantity::Known(prompt), WireQuantity::Known(total)) if prompt == total => {
            Some(prompt)
        }
        (WireQuantity::Known(prompt), WireQuantity::Missing) => Some(prompt),
        (WireQuantity::Missing, WireQuantity::Known(total)) => Some(total),
        (WireQuantity::Known(_), WireQuantity::Known(_)) => {
            return degraded_input_only_observation(profile, WireIssueReason::ComponentConflict);
        }
        (WireQuantity::Malformed, _) | (_, WireQuantity::Malformed) => {
            return degraded_input_only_observation(profile, WireIssueReason::MalformedValue);
        }
        (WireQuantity::Overflow, _) | (_, WireQuantity::Overflow) => {
            return degraded_input_only_observation(profile, WireIssueReason::ArithmeticOverflow);
        }
        (WireQuantity::Missing, WireQuantity::Missing) => None,
    };
    let Some(quantity) = quantity else {
        return degraded_input_only_observation(profile, WireIssueReason::ExpectedFieldMissing);
    };
    known_input_only_observation(profile, quantity)
}

pub fn observe_openai_rerank_usage_bytes(
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    let profile = WireUsageProfile::OpenAiRerank;
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return degraded_input_only_observation(profile, WireIssueReason::MalformedValue);
    };
    let Some(tokens) = body
        .as_object()
        .and_then(|body| body.get("meta"))
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("tokens"))
        .and_then(Value::as_object)
    else {
        let reason = if body
            .as_object()
            .and_then(|body| body.get("meta"))
            .and_then(Value::as_object)
            .and_then(|meta| meta.get("tokens"))
            .is_some()
        {
            WireIssueReason::MalformedValue
        } else {
            WireIssueReason::ExpectedFieldMissing
        };
        return degraded_input_only_observation(profile, reason);
    };
    match read_quantity(tokens, "input_tokens") {
        WireQuantity::Known(quantity) => known_input_only_observation(profile, quantity),
        other => degraded_input_only_observation(
            profile,
            other
                .issue_reason()
                .expect("non-known utility quantity must carry a controlled reason"),
        ),
    }
}

fn known_input_only_observation(
    profile: WireUsageProfile,
    quantity: i64,
) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    observation.observe_meter(
        WireMeter::TokenUncachedInput,
        quantity,
        WireEvidenceSource::ProviderReported,
    )?;
    Ok(observation)
}

fn degraded_input_only_observation(
    profile: WireUsageProfile,
    reason: WireIssueReason,
) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    observation.degrade(WireField::Meter(WireMeter::TokenUncachedInput), reason)?;
    Ok(observation)
}

fn openai_observation() -> WireUsageObservation {
    WireUsageObservation::dispatched(WireUsageProfile::OpenAiConversation)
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

fn observe_prompt_split(
    observation: &mut WireUsageObservation,
    prompt: WireQuantity,
    cached: WireQuantity,
) -> Result<(), WireUsageError> {
    if let WireQuantity::Known(cached) = cached {
        observation.observe_meter(
            WireMeter::TokenCacheRead,
            cached,
            WireEvidenceSource::ProviderReported,
        )?;
    } else {
        let reason = cached
            .issue_reason()
            .expect("non-known cache quantity must carry a controlled reason");
        degrade_fields(
            observation,
            [
                WireField::Meter(WireMeter::TokenCacheRead),
                WireField::Meter(WireMeter::TokenUncachedInput),
            ],
            reason,
        )?;
    }

    match (prompt, cached) {
        (WireQuantity::Known(prompt), WireQuantity::Known(cached)) if cached <= prompt => {
            observation.observe_meter(
                WireMeter::TokenUncachedInput,
                prompt - cached,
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
                .expect("non-known prompt quantity must carry a controlled reason"),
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
        observe_openai_response_usage(&body, true)
            .unwrap()
            .expect("required OpenAI Usage must yield an observation")
    }

    #[test]
    fn exact_usage_maps_mutually_exclusive_tokens_and_explicit_details() {
        let observed = observation(json!({"usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15,
            "prompt_tokens_details": {"cached_tokens": 3},
            "completion_tokens_details": {"reasoning_tokens": 2}
        }}));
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
        assert!(observed.issues().is_empty());
    }

    #[test]
    fn explicit_zero_is_known_but_missing_cache_and_reasoning_stay_unavailable() {
        let zero = observation(json!({"usage": {
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "total_tokens": 0,
            "prompt_tokens_details": {"cached_tokens": 0},
            "completion_tokens_details": {"reasoning_tokens": 0}
        }}));
        assert_eq!(
            zero.meters().get(WireMeter::TokenUncachedInput),
            WireValue::known(0, WireEvidenceSource::DerivedExact).unwrap(),
        );
        assert!(zero.issues().is_empty());

        let missing = observation(json!({"usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15
        }}));
        assert_eq!(
            missing.meters().get(WireMeter::TokenUncachedInput),
            WireValue::Unavailable,
        );
        assert_eq!(
            missing.meters().get(WireMeter::TokenCacheRead),
            WireValue::Unavailable,
        );
        assert_eq!(
            missing.details().get(WireDetail::ReasoningOutputTokens),
            WireValue::Unavailable,
            "reasoning must never be inferred from reported totals",
        );
        let issue = missing
            .issues()
            .iter()
            .find(|issue| issue.reason == WireIssueReason::ExpectedFieldMissing)
            .expect("missing optional details should be explicit");
        assert_eq!(
            issue.affected_fields,
            WireFieldSet::from_fields([
                WireField::Meter(WireMeter::TokenUncachedInput),
                WireField::Meter(WireMeter::TokenCacheRead),
                WireField::Detail(WireDetail::ReasoningOutputTokens),
            ]),
        );
    }

    #[test]
    fn malformed_overflow_and_conflicts_degrade_without_choosing_a_value() {
        let malformed = observation(json!({"usage": {
            "prompt_tokens": -1,
            "completion_tokens": "five",
            "total_tokens": 5,
            "prompt_tokens_details": null,
            "completion_tokens_details": {"reasoning_tokens": 1.5}
        }}));
        assert!(
            malformed
                .issues()
                .iter()
                .any(|issue| issue.reason == WireIssueReason::MalformedValue)
        );

        let overflow = observation(json!({"usage": {
            "prompt_tokens": 9223372036854775808_u64,
            "completion_tokens": 0,
            "total_tokens": 9223372036854775808_u64,
            "prompt_tokens_details": {"cached_tokens": 0},
            "completion_tokens_details": {"reasoning_tokens": 0}
        }}));
        assert!(
            overflow
                .issues()
                .iter()
                .any(|issue| issue.reason == WireIssueReason::ArithmeticOverflow)
        );

        for body in [
            json!({"usage": {
                "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5,
                "prompt_tokens_details": {"cached_tokens": 4},
                "completion_tokens_details": {"reasoning_tokens": 1}
            }}),
            json!({"usage": {
                "prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 99,
                "prompt_tokens_details": {"cached_tokens": 1},
                "completion_tokens_details": {"reasoning_tokens": 3}
            }}),
        ] {
            let conflict = observation(body);
            assert!(
                conflict
                    .issues()
                    .iter()
                    .any(|issue| issue.reason == WireIssueReason::ComponentConflict)
            );
        }
    }

    #[test]
    fn stream_chunks_ignore_absence_until_terminal_requires_usage() {
        assert!(
            observe_openai_response_usage(&json!({"choices": []}), false)
                .unwrap()
                .is_none()
        );
        let terminal = observation(json!({"choices": []}));
        let issue = terminal
            .issues()
            .iter()
            .find(|issue| issue.reason == WireIssueReason::ExpectedFieldMissing)
            .expect("terminal missing Usage should be explicit");
        assert_eq!(
            issue.affected_fields,
            WireFieldSet::from_fields(TOKEN_FIELDS)
        );
    }

    #[test]
    fn malformed_envelope_degrades_only_when_a_complete_usage_is_required() {
        assert!(
            observe_openai_response_usage_bytes(b"{", false)
                .unwrap()
                .is_none()
        );
        let terminal = observe_openai_response_usage_bytes(b"{", true)
            .unwrap()
            .expect("complete malformed body must yield a degraded observation");
        assert_eq!(terminal.issues().len(), 1);
        assert_eq!(terminal.issues()[0].reason, WireIssueReason::MalformedValue);
        assert_eq!(
            terminal.issues()[0].affected_fields,
            WireFieldSet::from_fields(TOKEN_FIELDS),
        );
    }

    #[test]
    fn embedding_usage_accepts_exact_prompt_or_input_only_total_without_estimating() {
        for (body, expected) in [
            (json!({"usage": {"prompt_tokens": 6, "total_tokens": 6}}), 6),
            (json!({"usage": {"total_tokens": 8}}), 8),
            (json!({"usage": {"prompt_tokens": 9}}), 9),
        ] {
            let observed =
                observe_openai_embedding_usage_bytes(&serde_json::to_vec(&body).unwrap()).unwrap();
            assert_eq!(
                observed.meters().get(WireMeter::TokenUncachedInput),
                WireValue::known(expected, WireEvidenceSource::ProviderReported).unwrap(),
            );
            assert!(observed.issues().is_empty());
        }
    }

    #[test]
    fn embedding_usage_conflicts_and_invalid_values_degrade_the_input_meter() {
        for (body, reason) in [
            (
                json!({"usage": {"prompt_tokens": 6, "total_tokens": 7}}),
                WireIssueReason::ComponentConflict,
            ),
            (
                json!({"usage": {"prompt_tokens": -1, "total_tokens": 7}}),
                WireIssueReason::MalformedValue,
            ),
            (
                json!({"usage": {"prompt_tokens": 9223372036854775808_u64}}),
                WireIssueReason::ArithmeticOverflow,
            ),
            (json!({"data": []}), WireIssueReason::ExpectedFieldMissing),
        ] {
            let observed =
                observe_openai_embedding_usage_bytes(&serde_json::to_vec(&body).unwrap()).unwrap();
            assert_eq!(
                observed.meters().get(WireMeter::TokenUncachedInput),
                WireValue::Unavailable,
            );
            assert_eq!(observed.issues()[0].reason, reason);
        }
    }

    #[test]
    fn rerank_usage_observes_only_the_explicit_meta_token_path() {
        let observed = observe_openai_rerank_usage_bytes(
            br#"{"meta":{"tokens":{"input_tokens":777}},"usage":{"total_tokens":999}}"#,
        )
        .unwrap();
        assert_eq!(
            observed.meters().get(WireMeter::TokenUncachedInput),
            WireValue::known(777, WireEvidenceSource::ProviderReported).unwrap(),
        );

        let unrelated =
            observe_openai_rerank_usage_bytes(br#"{"usage":{"total_tokens":999}}"#).unwrap();
        assert_eq!(
            unrelated.meters().get(WireMeter::TokenUncachedInput),
            WireValue::Unavailable,
        );
        assert_eq!(
            unrelated.issues()[0].reason,
            WireIssueReason::ExpectedFieldMissing,
        );
    }
}
