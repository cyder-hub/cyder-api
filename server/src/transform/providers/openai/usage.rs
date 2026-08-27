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

/// Strictly observes OpenAI Chat Completions Usage from the original upstream
/// wire object. The downstream projection is intentionally not an input.
///
/// During streaming, `usage_required=false` ignores ordinary chunks without a
/// Usage object. The terminal caller retries with `usage_required=true`, which
/// turns an absent final Usage snapshot into controlled missing-field issues.
pub(crate) fn observe_openai_response_usage(
    body: &Value,
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    let Some(usage) = body.get("usage").filter(|usage| !usage.is_null()) else {
        return if usage_required {
            let mut observation = openai_observation();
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
        let mut observation = openai_observation();
        degrade_fields(
            &mut observation,
            TOKEN_FIELDS,
            UsageIssueReason::MalformedValue,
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
    observe_direct_meter(&mut observation, UsageMeter::TokenOutput, completion)?;
    observe_direct_detail(
        &mut observation,
        UsageDetail::ReasoningOutputTokens,
        reasoning,
    )?;

    if let (WireQuantity::Known(output), WireQuantity::Known(reasoning)) = (completion, reasoning)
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
                UsageIssueReason::ComponentConflict,
            )?,
            None => degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                UsageIssueReason::ArithmeticOverflow,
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

pub(crate) fn observe_openai_response_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(body) => observe_openai_response_usage(&body, usage_required),
        Err(_) if usage_required => {
            let mut observation = openai_observation();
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

pub(crate) fn observe_openai_embedding_usage_bytes(
    body: &[u8],
) -> Result<UsageObservation, UsageDomainError> {
    let profile = UsageProducerProfile::OpenAiEmbedding;
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return degraded_input_only_observation(profile, UsageIssueReason::MalformedValue);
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
            UsageIssueReason::MalformedValue
        } else {
            UsageIssueReason::ExpectedFieldMissing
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
            return degraded_input_only_observation(profile, UsageIssueReason::ComponentConflict);
        }
        (WireQuantity::Malformed, _) | (_, WireQuantity::Malformed) => {
            return degraded_input_only_observation(profile, UsageIssueReason::MalformedValue);
        }
        (WireQuantity::Overflow, _) | (_, WireQuantity::Overflow) => {
            return degraded_input_only_observation(profile, UsageIssueReason::ArithmeticOverflow);
        }
        (WireQuantity::Missing, WireQuantity::Missing) => None,
    };
    let Some(quantity) = quantity else {
        return degraded_input_only_observation(profile, UsageIssueReason::ExpectedFieldMissing);
    };
    known_input_only_observation(profile, quantity)
}

pub(crate) fn observe_openai_rerank_usage_bytes(
    body: &[u8],
) -> Result<UsageObservation, UsageDomainError> {
    let profile = UsageProducerProfile::OpenAiRerank;
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return degraded_input_only_observation(profile, UsageIssueReason::MalformedValue);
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
            UsageIssueReason::MalformedValue
        } else {
            UsageIssueReason::ExpectedFieldMissing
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
    profile: UsageProducerProfile,
    quantity: i64,
) -> Result<UsageObservation, UsageDomainError> {
    let mut observation = UsageObservation::dispatched(profile);
    observation.observe_meter(
        UsageMeter::TokenUncachedInput,
        quantity,
        UsageEvidenceSource::ProviderReported,
    )?;
    Ok(observation)
}

fn degraded_input_only_observation(
    profile: UsageProducerProfile,
    reason: UsageIssueReason,
) -> Result<UsageObservation, UsageDomainError> {
    let mut observation = UsageObservation::dispatched(profile);
    observation.degrade(UsageField::Meter(UsageMeter::TokenUncachedInput), reason)?;
    Ok(observation)
}

fn openai_observation() -> UsageObservation {
    UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration)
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
    observation: &mut UsageObservation,
    prompt: WireQuantity,
    cached: WireQuantity,
) -> Result<(), UsageDomainError> {
    if let WireQuantity::Known(cached) = cached {
        observation.observe_meter(
            UsageMeter::TokenCacheRead,
            cached,
            UsageEvidenceSource::ProviderReported,
        )?;
    } else {
        let reason = cached
            .issue_reason()
            .expect("non-known cache quantity must carry a controlled reason");
        degrade_fields(
            observation,
            [
                UsageField::Meter(UsageMeter::TokenCacheRead),
                UsageField::Meter(UsageMeter::TokenUncachedInput),
            ],
            reason,
        )?;
    }

    match (prompt, cached) {
        (WireQuantity::Known(prompt), WireQuantity::Known(cached)) if cached <= prompt => {
            observation.observe_meter(
                UsageMeter::TokenUncachedInput,
                prompt - cached,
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
                .expect("non-known prompt quantity must carry a controlled reason"),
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
            zero.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert!(zero.issues().is_empty());

        let missing = observation(json!({"usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15
        }}));
        assert_eq!(
            missing.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::Unavailable,
        );
        assert_eq!(
            missing.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::Unavailable,
        );
        assert_eq!(
            missing.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::Unavailable,
            "reasoning must never be inferred from reported totals",
        );
        let issue = missing
            .issues()
            .iter()
            .find(|issue| issue.reason == UsageIssueReason::ExpectedFieldMissing)
            .expect("missing optional details should be explicit");
        assert_eq!(
            issue.affected_fields,
            UsageFieldSet::from_fields([
                UsageField::Meter(UsageMeter::TokenUncachedInput),
                UsageField::Meter(UsageMeter::TokenCacheRead),
                UsageField::Detail(UsageDetail::ReasoningOutputTokens),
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
                .any(|issue| issue.reason == UsageIssueReason::MalformedValue)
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
                .any(|issue| issue.reason == UsageIssueReason::ArithmeticOverflow)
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
                    .any(|issue| issue.reason == UsageIssueReason::ComponentConflict)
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
            .find(|issue| issue.reason == UsageIssueReason::ExpectedFieldMissing)
            .expect("terminal missing Usage should be explicit");
        assert_eq!(
            issue.affected_fields,
            UsageFieldSet::from_fields(TOKEN_FIELDS)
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
        assert_eq!(
            terminal.issues()[0].reason,
            UsageIssueReason::MalformedValue
        );
        assert_eq!(
            terminal.issues()[0].affected_fields,
            UsageFieldSet::from_fields(TOKEN_FIELDS),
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
                observed.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(expected, UsageEvidenceSource::ProviderReported).unwrap(),
            );
            assert!(observed.issues().is_empty());
        }
    }

    #[test]
    fn embedding_usage_conflicts_and_invalid_values_degrade_the_input_meter() {
        for (body, reason) in [
            (
                json!({"usage": {"prompt_tokens": 6, "total_tokens": 7}}),
                UsageIssueReason::ComponentConflict,
            ),
            (
                json!({"usage": {"prompt_tokens": -1, "total_tokens": 7}}),
                UsageIssueReason::MalformedValue,
            ),
            (
                json!({"usage": {"prompt_tokens": 9223372036854775808_u64}}),
                UsageIssueReason::ArithmeticOverflow,
            ),
            (json!({"data": []}), UsageIssueReason::ExpectedFieldMissing),
        ] {
            let observed =
                observe_openai_embedding_usage_bytes(&serde_json::to_vec(&body).unwrap()).unwrap();
            assert_eq!(
                observed.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::Unavailable,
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
            observed.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(777, UsageEvidenceSource::ProviderReported).unwrap(),
        );

        let unrelated =
            observe_openai_rerank_usage_bytes(br#"{"usage":{"total_tokens":999}}"#).unwrap();
        assert_eq!(
            unrelated.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::Unavailable,
        );
        assert_eq!(
            unrelated.issues()[0].reason,
            UsageIssueReason::ExpectedFieldMissing,
        );
    }
}
