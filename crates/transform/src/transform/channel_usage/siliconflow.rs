use serde_json::Value;

use super::ObjectPairs;
use crate::wire_usage::{
    WireDetail as D, WireEvidenceSource as S, WireField as F, WireIssueReason as R, WireMeter as M,
    WireUsageError, WireUsageObservation, WireUsageProfile,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Q {
    Known(i64),
    Missing,
    Invalid(R),
}

impl Q {
    fn read(value: Option<&Value>) -> Self {
        match value {
            None => Self::Missing,
            Some(Value::Number(number)) => match number.as_i64() {
                Some(value) if value >= 0 => Self::Known(value),
                Some(_) => Self::Invalid(R::MalformedValue),
                None if number.as_u64().is_some() => Self::Invalid(R::ArithmeticOverflow),
                None => Self::Invalid(R::MalformedValue),
            },
            Some(_) => Self::Invalid(R::MalformedValue),
        }
    }

    fn reason(self) -> R {
        match self {
            Self::Missing => R::ExpectedFieldMissing,
            Self::Invalid(reason) => reason,
            Self::Known(_) => unreachable!("known quantities have no issue reason"),
        }
    }
}

fn fields(profile: WireUsageProfile) -> Vec<F> {
    F::ALL
        .into_iter()
        .filter(|field| match field {
            F::Meter(meter) => {
                matches!(
                    meter,
                    M::TokenUncachedInput | M::TokenCacheWrite | M::TokenCacheRead | M::TokenOutput
                ) && profile.is_meter_applicable(*meter)
            }
            F::Detail(detail) => profile.is_detail_applicable(*detail),
        })
        .collect()
}

fn degrade(
    observation: &mut WireUsageObservation,
    fields: impl IntoIterator<Item = F>,
    reason: R,
) -> Result<(), WireUsageError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}

fn degraded(profile: WireUsageProfile, reason: R) -> Result<WireUsageObservation, WireUsageError> {
    let mut observation = WireUsageObservation::dispatched(profile);
    degrade(&mut observation, fields(profile), reason)?;
    Ok(observation)
}

fn meter(
    observation: &mut WireUsageObservation,
    field: M,
    quantity: Q,
    source: S,
) -> Result<(), WireUsageError> {
    match quantity {
        Q::Known(value) => observation.observe_meter(field, value, source),
        other => observation.degrade(F::Meter(field), other.reason()),
    }
}

fn aliases(first: Q, second: Q) -> Q {
    match (first, second) {
        (Q::Missing, value) | (value, Q::Missing) => value,
        (Q::Known(left), Q::Known(right)) if left == right => Q::Known(left),
        (Q::Known(_), Q::Known(_)) => Q::Invalid(R::ComponentConflict),
        (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
    }
}

fn split(total: Q, part: Q) -> Q {
    match (total, part) {
        (Q::Known(total), Q::Known(part)) if part <= total => Q::Known(total - part),
        (Q::Known(_), Q::Known(_)) => Q::Invalid(R::ComponentConflict),
        (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
        _ => Q::Missing,
    }
}

fn nested(value: &Value, container: &str, field: &str) -> Q {
    match value.get(container) {
        None => Q::Missing,
        Some(Value::Object(object)) => Q::read(object.get(field)),
        Some(_) => Q::Invalid(R::MalformedValue),
    }
}

fn usage<'a>(body: &'a Value, profile: WireUsageProfile) -> Option<&'a Value> {
    if profile == WireUsageProfile::SiliconflowMessagesConversation {
        body.get("usage")
            .or_else(|| body.get("message").and_then(|value| value.get("usage")))
            .or_else(|| body.get("delta").and_then(|value| value.get("usage")))
    } else {
        body.get("usage")
    }
}

pub(in crate::transform) fn observe_generation_bytes(
    profile: WireUsageProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    let value = match serde_json::from_slice::<Value>(body) {
        Ok(value) => value,
        Err(_) if !required => return Ok(None),
        Err(_) => return Ok(Some(degraded(profile, R::MalformedValue)?)),
    };
    let conflicts = duplicate_fields(profile, body);
    observe_generation_value(profile, &value, required, &conflicts)
}

pub(in crate::transform) fn observe_generation_value(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
    conflicts: &[F],
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    if !matches!(
        profile,
        WireUsageProfile::SiliconflowChatConversation
            | WireUsageProfile::SiliconflowMessagesConversation
    ) {
        return Err(WireUsageError::ProducerProfileMismatch {
            expected: WireUsageProfile::SiliconflowChatConversation,
            observed: profile,
        });
    }
    let Some(usage) = usage(body, profile).filter(|value| !value.is_null()) else {
        return if required {
            Ok(Some(degraded(profile, R::ExpectedFieldMissing)?))
        } else {
            Ok(None)
        };
    };
    let Some(usage) = usage.as_object() else {
        return Ok(Some(degraded(profile, R::MalformedValue)?));
    };
    let mut observation = WireUsageObservation::dispatched(profile);
    if profile == WireUsageProfile::SiliconflowChatConversation {
        let prompt = Q::read(usage.get("prompt_tokens"));
        let completion = Q::read(usage.get("completion_tokens"));
        let total = Q::read(usage.get("total_tokens"));
        let cached = aliases(
            nested(
                &Value::Object(usage.clone()),
                "prompt_tokens_details",
                "cached_tokens",
            ),
            Q::read(usage.get("prompt_cache_hit_tokens")),
        );
        let miss = Q::read(usage.get("prompt_cache_miss_tokens"));
        meter(
            &mut observation,
            M::TokenCacheRead,
            cached,
            S::ProviderReported,
        )?;
        meter(
            &mut observation,
            M::TokenUncachedInput,
            if miss == Q::Missing {
                split(prompt, cached)
            } else {
                miss
            },
            if miss == Q::Missing {
                S::DerivedExact
            } else {
                S::ProviderReported
            },
        )?;
        meter(
            &mut observation,
            M::TokenOutput,
            completion,
            S::ProviderReported,
        )?;
        let reasoning = nested(
            &Value::Object(usage.clone()),
            "completion_tokens_details",
            "reasoning_tokens",
        );
        match reasoning {
            Q::Known(value) => {
                observation.observe_detail(D::ReasoningOutputTokens, value, S::ProviderReported)?
            }
            Q::Invalid(reason) => {
                observation.degrade(F::Detail(D::ReasoningOutputTokens), reason)?
            }
            Q::Missing => {}
        }
        if let (Q::Known(prompt), Q::Known(cached), Q::Known(miss)) = (prompt, cached, miss) {
            match cached.checked_add(miss) {
                Some(parts) if parts == prompt => {}
                Some(_) => degrade(
                    &mut observation,
                    [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                    R::ComponentConflict,
                )?,
                None => degrade(
                    &mut observation,
                    [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)],
                    R::ArithmeticOverflow,
                )?,
            }
        }
        if let (Q::Known(output), Q::Known(reasoning)) = (completion, reasoning)
            && reasoning > output
        {
            degrade(
                &mut observation,
                [
                    F::Meter(M::TokenOutput),
                    F::Detail(D::ReasoningOutputTokens),
                ],
                R::ComponentConflict,
            )?;
        }
        match (prompt, completion, total) {
            (Q::Known(input), Q::Known(output), Q::Known(total)) => {
                match input.checked_add(output) {
                    Some(sum) if sum == total => {}
                    Some(_) => degrade(&mut observation, fields(profile), R::ComponentConflict)?,
                    None => degrade(&mut observation, fields(profile), R::ArithmeticOverflow)?,
                }
            }
            (_, _, Q::Invalid(reason)) => degrade(&mut observation, fields(profile), reason)?,
            _ => {}
        }
    } else {
        for (meter_id, field) in [
            (M::TokenUncachedInput, "input_tokens"),
            (M::TokenCacheWrite, "cache_creation_input_tokens"),
            (M::TokenCacheRead, "cache_read_input_tokens"),
            (M::TokenOutput, "output_tokens"),
        ] {
            meter(
                &mut observation,
                meter_id,
                Q::read(usage.get(field)),
                S::ProviderReported,
            )?;
        }
        let known = |field| match Q::read(usage.get(field)) {
            Q::Known(value) => Some(value),
            _ => None,
        };
        if let (Some(input), Some(write), Some(read)) = (
            known("input_tokens"),
            known("cache_creation_input_tokens"),
            known("cache_read_input_tokens"),
        ) {
            let total_input = input
                .checked_add(write)
                .and_then(|value| value.checked_add(read));
            if total_input.is_none() {
                degrade(
                    &mut observation,
                    [
                        F::Meter(M::TokenUncachedInput),
                        F::Meter(M::TokenCacheWrite),
                        F::Meter(M::TokenCacheRead),
                    ],
                    R::ArithmeticOverflow,
                )?;
            } else if known("output_tokens").is_some_and(|output| {
                total_input
                    .and_then(|input| input.checked_add(output))
                    .is_none()
            }) {
                degrade(&mut observation, fields(profile), R::ArithmeticOverflow)?;
            }
        }
    }
    if !conflicts.is_empty() {
        degrade(
            &mut observation,
            conflicts.iter().copied(),
            R::ComponentConflict,
        )?;
    }
    Ok(Some(observation))
}

pub(in crate::transform) fn observe_utility_bytes(
    profile: WireUsageProfile,
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    if !matches!(
        profile,
        WireUsageProfile::SiliconflowEmbedding | WireUsageProfile::SiliconflowRerank
    ) {
        return Err(WireUsageError::ProducerProfileMismatch {
            expected: WireUsageProfile::SiliconflowEmbedding,
            observed: profile,
        });
    }
    let Ok(body_value) = serde_json::from_slice::<Value>(body) else {
        return degraded(profile, R::MalformedValue);
    };
    let quantity = if profile == WireUsageProfile::SiliconflowEmbedding {
        let prompt = Q::read(
            body_value
                .get("usage")
                .and_then(|usage| usage.get("prompt_tokens")),
        );
        let total = Q::read(
            body_value
                .get("usage")
                .and_then(|usage| usage.get("total_tokens")),
        );
        match (prompt, total) {
            (Q::Known(prompt), Q::Known(total)) if prompt == total => Q::Known(prompt),
            (Q::Known(prompt), Q::Missing) => Q::Known(prompt),
            (Q::Known(_), Q::Known(_)) => Q::Invalid(R::ComponentConflict),
            (Q::Invalid(reason), _) | (_, Q::Invalid(reason)) => Q::Invalid(reason),
            (Q::Missing, _) => Q::Missing,
        }
    } else {
        Q::read(
            body_value
                .get("meta")
                .and_then(|meta| meta.get("tokens"))
                .and_then(|tokens| tokens.get("input_tokens")),
        )
    };
    let mut observation = WireUsageObservation::dispatched(profile);
    meter(
        &mut observation,
        M::TokenUncachedInput,
        quantity,
        S::ProviderReported,
    )?;
    let conflicts = duplicate_fields(profile, body);
    if !conflicts.is_empty() {
        degrade(&mut observation, conflicts, R::ComponentConflict)?;
    }
    Ok(observation)
}

pub(in crate::transform) fn observe_images_bytes(
    body: &[u8],
) -> Result<WireUsageObservation, WireUsageError> {
    let profile = WireUsageProfile::SiliconflowImages;
    let mut observation = WireUsageObservation::dispatched(profile);
    match crate::siliconflow_images::SiliconflowImagesResponse::parse(body)
        .ok()
        .and_then(|response| i64::try_from(response.output_count()).ok())
    {
        Some(count) => observation.observe_meter(M::ImageOutputCount, count, S::DerivedExact)?,
        None => observation.degrade(F::Meter(M::ImageOutputCount), R::MalformedValue)?,
    }
    let conflicts = duplicate_fields(profile, body);
    if !conflicts.is_empty() {
        degrade(&mut observation, conflicts, R::ComponentConflict)?;
    }
    Ok(observation)
}

fn pairs(raw: &[u8]) -> Option<ObjectPairs<'_>> {
    serde_json::from_slice(raw).ok()
}

fn values<'a>(pairs: &'a ObjectPairs<'a>, key: &str) -> Vec<&'a serde_json::value::RawValue> {
    pairs
        .0
        .iter()
        .filter(|(name, _)| name == key)
        .map(|(_, value)| *value)
        .collect()
}

fn push_if_duplicate(fields: &mut Vec<F>, object: &ObjectPairs<'_>, key: &str, affected: &[F]) {
    if values(object, key).len() > 1 {
        fields.extend_from_slice(affected);
    }
}

pub(in crate::transform) fn duplicate_fields(profile: WireUsageProfile, raw: &[u8]) -> Vec<F> {
    let Some(root) = pairs(raw) else {
        return Vec::new();
    };
    let mut conflicts = Vec::new();
    if profile == WireUsageProfile::SiliconflowImages {
        push_if_duplicate(
            &mut conflicts,
            &root,
            "images",
            &[F::Meter(M::ImageOutputCount)],
        );
        return conflicts;
    }
    if profile == WireUsageProfile::SiliconflowRerank {
        let metas = values(&root, "meta");
        if metas.len() > 1 {
            return vec![F::Meter(M::TokenUncachedInput)];
        }
        let Some(meta) = metas
            .first()
            .and_then(|value| pairs(value.get().as_bytes()))
        else {
            return Vec::new();
        };
        let tokens = values(&meta, "tokens");
        if tokens.len() > 1 {
            return vec![F::Meter(M::TokenUncachedInput)];
        }
        if let Some(tokens) = tokens
            .first()
            .and_then(|value| pairs(value.get().as_bytes()))
        {
            push_if_duplicate(
                &mut conflicts,
                &tokens,
                "input_tokens",
                &[F::Meter(M::TokenUncachedInput)],
            );
        }
        return conflicts;
    }
    if profile == WireUsageProfile::SiliconflowMessagesConversation {
        let root_usages = values(&root, "usage");
        let mut usage_sources = root_usages.len();
        if root_usages.len() > 1 {
            return fields(profile);
        }
        if let Some(raw_usage) = root_usages.first() {
            conflicts.extend(message_usage_duplicate_fields(raw_usage.get().as_bytes()));
        }
        for container in ["message", "delta"] {
            let nested_containers = values(&root, container);
            if nested_containers.len() > 1 {
                return fields(profile);
            }
            if let Some(container) = nested_containers
                .first()
                .and_then(|value| pairs(value.get().as_bytes()))
            {
                let nested_usages = values(&container, "usage");
                usage_sources += nested_usages.len();
                if nested_usages.len() > 1 || usage_sources > 1 {
                    return fields(profile);
                }
                if let Some(raw_usage) = nested_usages.first() {
                    conflicts.extend(message_usage_duplicate_fields(raw_usage.get().as_bytes()));
                }
            }
        }
        return F::ALL
            .into_iter()
            .filter(|field| conflicts.contains(field))
            .collect();
    }
    let usages = values(&root, "usage");
    if usages.len() > 1 {
        return fields(profile);
    }
    let Some(usage) = usages
        .first()
        .and_then(|value| pairs(value.get().as_bytes()))
    else {
        return Vec::new();
    };
    if profile == WireUsageProfile::SiliconflowChatConversation {
        let input = [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)];
        let output = [
            F::Meter(M::TokenOutput),
            F::Detail(D::ReasoningOutputTokens),
        ];
        push_if_duplicate(&mut conflicts, &usage, "prompt_tokens", &input);
        push_if_duplicate(&mut conflicts, &usage, "prompt_cache_hit_tokens", &input);
        push_if_duplicate(
            &mut conflicts,
            &usage,
            "prompt_cache_miss_tokens",
            &[F::Meter(M::TokenUncachedInput)],
        );
        push_if_duplicate(&mut conflicts, &usage, "completion_tokens", &output);
        push_if_duplicate(&mut conflicts, &usage, "total_tokens", &fields(profile));
        for (container, field, affected) in [
            ("prompt_tokens_details", "cached_tokens", input.as_slice()),
            (
                "completion_tokens_details",
                "reasoning_tokens",
                output.as_slice(),
            ),
        ] {
            let containers = values(&usage, container);
            if containers.len() > 1 {
                conflicts.extend_from_slice(affected);
            } else if let Some(details) = containers
                .first()
                .and_then(|value| pairs(value.get().as_bytes()))
            {
                push_if_duplicate(&mut conflicts, &details, field, affected);
            }
        }
    } else if profile == WireUsageProfile::SiliconflowEmbedding {
        push_if_duplicate(
            &mut conflicts,
            &usage,
            "prompt_tokens",
            &[F::Meter(M::TokenUncachedInput)],
        );
        push_if_duplicate(
            &mut conflicts,
            &usage,
            "total_tokens",
            &[F::Meter(M::TokenUncachedInput)],
        );
    }
    F::ALL
        .into_iter()
        .filter(|field| conflicts.contains(field))
        .collect()
}

fn message_usage_duplicate_fields(raw: &[u8]) -> Vec<F> {
    let Some(usage) = pairs(raw) else {
        return Vec::new();
    };
    let mut conflicts = Vec::new();
    for (field, meter_id) in [
        ("input_tokens", M::TokenUncachedInput),
        ("cache_creation_input_tokens", M::TokenCacheWrite),
        ("cache_read_input_tokens", M::TokenCacheRead),
        ("output_tokens", M::TokenOutput),
    ] {
        push_if_duplicate(&mut conflicts, &usage, field, &[F::Meter(meter_id)]);
    }
    conflicts
}

#[cfg(test)]
mod tests;
