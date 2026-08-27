use serde_json::{Map, Value};

use crate::domain::usage::{
    UsageDetail, UsageDomainError, UsageEvidenceSource, UsageField, UsageIssueReason, UsageMeter,
    UsageObservation, UsageProducerProfile,
};
use crate::transform::unified::UnifiedUsage;

use super::payload::{GeminiUsageMetadata, Modality, ModalityTokenCount};

const GEMINI_USAGE_FIELDS: [UsageField; 6] = [
    UsageField::Meter(UsageMeter::TokenUncachedInput),
    UsageField::Meter(UsageMeter::TokenCacheRead),
    UsageField::Meter(UsageMeter::TokenOutput),
    UsageField::Detail(UsageDetail::ReasoningOutputTokens),
    UsageField::Detail(UsageDetail::ImageInputTokens),
    UsageField::Detail(UsageDetail::ImageOutputTokens),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireQuantity {
    Known(i64),
    Missing,
    Malformed,
    Overflow,
    ComponentConflict,
}

impl WireQuantity {
    const fn issue_reason(self) -> Option<UsageIssueReason> {
        match self {
            Self::Known(_) => None,
            Self::Missing => Some(UsageIssueReason::ExpectedFieldMissing),
            Self::Malformed => Some(UsageIssueReason::MalformedValue),
            Self::Overflow => Some(UsageIssueReason::ArithmeticOverflow),
            Self::ComponentConflict => Some(UsageIssueReason::ComponentConflict),
        }
    }

    const fn invalid_reason(self) -> Option<UsageIssueReason> {
        match self {
            Self::Malformed => Some(UsageIssueReason::MalformedValue),
            Self::Overflow => Some(UsageIssueReason::ArithmeticOverflow),
            Self::ComponentConflict => Some(UsageIssueReason::ComponentConflict),
            Self::Known(_) | Self::Missing => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ResolvedQuantity {
    quantity: Option<i64>,
    source: Option<UsageEvidenceSource>,
}

impl ResolvedQuantity {
    const fn provider(quantity: i64) -> Self {
        Self {
            quantity: Some(quantity),
            source: Some(UsageEvidenceSource::ProviderReported),
        }
    }

    const fn derived(quantity: i64) -> Self {
        Self {
            quantity: Some(quantity),
            source: Some(UsageEvidenceSource::DerivedExact),
        }
    }
}

/// Strictly observes Gemini/Vertex generation Usage from the original wire.
/// The official total is validated against prompt + candidates + tool-use
/// prompt + thoughts. Missing optional components are solved only when the
/// non-negative linear equation has a unique value.
pub(crate) fn observe_gemini_usage(
    body: &Value,
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    let Some(usage) = body.get("usageMetadata").filter(|usage| !usage.is_null()) else {
        return if usage_required {
            let mut observation = gemini_observation();
            degrade_fields(
                &mut observation,
                GEMINI_USAGE_FIELDS,
                UsageIssueReason::ExpectedFieldMissing,
            )?;
            Ok(Some(observation))
        } else {
            Ok(None)
        };
    };
    let Some(usage) = usage.as_object() else {
        let mut observation = gemini_observation();
        degrade_fields(
            &mut observation,
            GEMINI_USAGE_FIELDS,
            UsageIssueReason::MalformedValue,
        )?;
        return Ok(Some(observation));
    };

    let mut observation = gemini_observation();
    let prompt = read_quantity(usage, "promptTokenCount");
    let candidates = read_quantity(usage, "candidatesTokenCount");
    let total = read_quantity(usage, "totalTokenCount");
    let thoughts = read_quantity(usage, "thoughtsTokenCount");
    let cached = read_quantity(usage, "cachedContentTokenCount");
    let tool_use = read_quantity(usage, "toolUsePromptTokenCount");

    let core_invalid_reason = [prompt, candidates, total, thoughts, tool_use]
        .into_iter()
        .find_map(WireQuantity::invalid_reason);
    if let Some(reason) = core_invalid_reason {
        degrade_fields(&mut observation, GEMINI_USAGE_FIELDS, reason)?;
    } else if let (WireQuantity::Known(prompt), WireQuantity::Known(total)) = (prompt, total) {
        match resolve_gemini_components(prompt, total, candidates, tool_use, thoughts) {
            Ok((candidates, tool_use, thoughts)) => {
                observe_gemini_token_components(
                    &mut observation,
                    prompt,
                    cached,
                    total,
                    candidates,
                    tool_use,
                    thoughts,
                )?;
                observe_gemini_image_details(
                    &mut observation,
                    usage,
                    prompt,
                    candidates,
                    tool_use,
                    cached,
                )?;
            }
            Err(reason) => {
                degrade_fields(&mut observation, GEMINI_USAGE_FIELDS, reason)?;
            }
        }
    } else {
        let reason = [prompt, total]
            .into_iter()
            .find_map(WireQuantity::issue_reason)
            .expect("a non-known required Gemini quantity must have a reason");
        degrade_fields(&mut observation, GEMINI_USAGE_FIELDS, reason)?;
    }

    Ok(Some(observation))
}

pub(crate) fn observe_gemini_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<UsageObservation>, UsageDomainError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(body) => observe_gemini_usage(&body, usage_required),
        Err(_) if usage_required => {
            let mut observation = gemini_observation();
            degrade_fields(
                &mut observation,
                GEMINI_USAGE_FIELDS,
                UsageIssueReason::MalformedValue,
            )?;
            Ok(Some(observation))
        }
        Err(_) => Ok(None),
    }
}

fn gemini_observation() -> UsageObservation {
    UsageObservation::dispatched(UsageProducerProfile::GeminiGeneration)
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

fn resolve_gemini_components(
    prompt: i64,
    total: i64,
    candidates: WireQuantity,
    tool_use: WireQuantity,
    thoughts: WireQuantity,
) -> Result<(ResolvedQuantity, ResolvedQuantity, ResolvedQuantity), UsageIssueReason> {
    let mut resolved = [candidates, tool_use, thoughts].map(|value| match value {
        WireQuantity::Known(quantity) => ResolvedQuantity::provider(quantity),
        WireQuantity::Missing => ResolvedQuantity::default(),
        WireQuantity::Malformed | WireQuantity::Overflow | WireQuantity::ComponentConflict => {
            unreachable!("invalid Gemini components are rejected before linear resolution")
        }
    });
    let known_sum = resolved.iter().try_fold(prompt, |sum, value| {
        value
            .quantity
            .map_or(Some(sum), |quantity| sum.checked_add(quantity))
    });
    let Some(known_sum) = known_sum else {
        return Err(UsageIssueReason::ArithmeticOverflow);
    };
    let Some(residual) = total.checked_sub(known_sum) else {
        return Err(UsageIssueReason::ArithmeticOverflow);
    };
    if residual < 0 {
        return Err(UsageIssueReason::ComponentConflict);
    }
    let missing = resolved
        .iter()
        .enumerate()
        .filter_map(|(index, value)| value.quantity.is_none().then_some(index))
        .collect::<Vec<_>>();
    match missing.as_slice() {
        [] if residual == 0 => {}
        [] => return Err(UsageIssueReason::ComponentConflict),
        [index] => resolved[*index] = ResolvedQuantity::derived(residual),
        _ if residual == 0 => {
            for index in missing {
                resolved[index] = ResolvedQuantity::derived(0);
            }
        }
        _ => {}
    }
    Ok((resolved[0], resolved[1], resolved[2]))
}

fn observe_gemini_token_components(
    observation: &mut UsageObservation,
    prompt: i64,
    cached: WireQuantity,
    total: i64,
    _candidates: ResolvedQuantity,
    tool_use: ResolvedQuantity,
    thoughts: ResolvedQuantity,
) -> Result<(), UsageDomainError> {
    match cached {
        WireQuantity::Known(cached) if cached <= prompt => {
            observation.observe_meter(
                UsageMeter::TokenCacheRead,
                cached,
                UsageEvidenceSource::ProviderReported,
            )?;
            if let Some(tool_use) = tool_use.quantity {
                let Some(uncached) = prompt
                    .checked_sub(cached)
                    .and_then(|prompt| prompt.checked_add(tool_use))
                else {
                    degrade_fields(
                        observation,
                        [UsageField::Meter(UsageMeter::TokenUncachedInput)],
                        UsageIssueReason::ArithmeticOverflow,
                    )?;
                    return Ok(());
                };
                observation.observe_meter(
                    UsageMeter::TokenUncachedInput,
                    uncached,
                    UsageEvidenceSource::DerivedExact,
                )?;
            } else {
                observation.degrade(
                    UsageField::Meter(UsageMeter::TokenUncachedInput),
                    UsageIssueReason::ExpectedFieldMissing,
                )?;
            }
        }
        WireQuantity::Known(_) => degrade_fields(
            observation,
            [
                UsageField::Meter(UsageMeter::TokenUncachedInput),
                UsageField::Meter(UsageMeter::TokenCacheRead),
            ],
            UsageIssueReason::ComponentConflict,
        )?,
        other => degrade_fields(
            observation,
            [
                UsageField::Meter(UsageMeter::TokenUncachedInput),
                UsageField::Meter(UsageMeter::TokenCacheRead),
            ],
            other
                .issue_reason()
                .expect("non-known Gemini cache must have a reason"),
        )?,
    }

    if let Some(tool_use) = tool_use.quantity {
        match total
            .checked_sub(prompt)
            .and_then(|rest| rest.checked_sub(tool_use))
        {
            Some(output) if output >= 0 => observation.observe_meter(
                UsageMeter::TokenOutput,
                output,
                UsageEvidenceSource::DerivedExact,
            )?,
            Some(_) => observation.degrade(
                UsageField::Meter(UsageMeter::TokenOutput),
                UsageIssueReason::ComponentConflict,
            )?,
            None => observation.degrade(
                UsageField::Meter(UsageMeter::TokenOutput),
                UsageIssueReason::ArithmeticOverflow,
            )?,
        }
    } else {
        observation.degrade(
            UsageField::Meter(UsageMeter::TokenOutput),
            UsageIssueReason::ExpectedFieldMissing,
        )?;
    }

    match (thoughts.quantity, thoughts.source) {
        (Some(quantity), Some(source)) => {
            observation.observe_detail(UsageDetail::ReasoningOutputTokens, quantity, source)?
        }
        _ => observation.degrade(
            UsageField::Detail(UsageDetail::ReasoningOutputTokens),
            UsageIssueReason::ExpectedFieldMissing,
        )?,
    }
    Ok(())
}

fn observe_gemini_image_details(
    observation: &mut UsageObservation,
    usage: &Map<String, Value>,
    prompt: i64,
    candidates: ResolvedQuantity,
    tool_use: ResolvedQuantity,
    cached: WireQuantity,
) -> Result<(), UsageDomainError> {
    if let WireQuantity::Known(cached) = cached
        && usage.contains_key("cacheTokensDetails")
    {
        let cache_details = exact_image_total(usage, "cacheTokensDetails", Some(cached));
        if let Some(reason) = cache_details.issue_reason() {
            degrade_fields(
                observation,
                [
                    UsageField::Meter(UsageMeter::TokenUncachedInput),
                    UsageField::Meter(UsageMeter::TokenCacheRead),
                ],
                reason,
            )?;
        }
    }

    let prompt_image = exact_image_total(usage, "promptTokensDetails", Some(prompt));
    let tool_image = exact_image_total(usage, "toolUsePromptTokensDetails", tool_use.quantity);
    match (prompt_image, tool_image) {
        (WireQuantity::Known(prompt), WireQuantity::Known(tool)) => {
            match prompt.checked_add(tool) {
                Some(quantity) => observation.observe_detail(
                    UsageDetail::ImageInputTokens,
                    quantity,
                    UsageEvidenceSource::DerivedExact,
                )?,
                None => observation.degrade(
                    UsageField::Detail(UsageDetail::ImageInputTokens),
                    UsageIssueReason::ArithmeticOverflow,
                )?,
            }
        }
        (left, right) => observation.degrade(
            UsageField::Detail(UsageDetail::ImageInputTokens),
            left.issue_reason()
                .or_else(|| right.issue_reason())
                .expect("a non-known Gemini input modality breakdown must have a reason"),
        )?,
    }

    match exact_image_total(usage, "candidatesTokensDetails", candidates.quantity) {
        WireQuantity::Known(quantity) => observation.observe_detail(
            UsageDetail::ImageOutputTokens,
            quantity,
            UsageEvidenceSource::DerivedExact,
        )?,
        other => observation.degrade(
            UsageField::Detail(UsageDetail::ImageOutputTokens),
            other
                .issue_reason()
                .expect("a non-known Gemini output modality breakdown must have a reason"),
        )?,
    }
    Ok(())
}

fn exact_image_total(usage: &Map<String, Value>, field: &str, parent: Option<i64>) -> WireQuantity {
    let Some(parent) = parent else {
        return WireQuantity::Missing;
    };
    let Some(details) = usage.get(field) else {
        return if parent == 0 {
            WireQuantity::Known(0)
        } else {
            WireQuantity::Missing
        };
    };
    let Some(details) = details.as_array() else {
        return WireQuantity::Malformed;
    };
    let mut total = 0_i64;
    let mut image = 0_i64;
    for detail in details {
        let Some(detail) = detail.as_object() else {
            return WireQuantity::Malformed;
        };
        let Some(modality) = detail.get("modality").and_then(Value::as_str) else {
            return WireQuantity::Malformed;
        };
        let quantity = read_quantity(detail, "tokenCount");
        let WireQuantity::Known(quantity) = quantity else {
            return quantity;
        };
        let Some(next_total) = total.checked_add(quantity) else {
            return WireQuantity::Overflow;
        };
        total = next_total;
        if modality == "IMAGE" {
            let Some(next_image) = image.checked_add(quantity) else {
                return WireQuantity::Overflow;
            };
            image = next_image;
        }
    }
    if total == parent {
        WireQuantity::Known(image)
    } else {
        WireQuantity::ComponentConflict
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeminiUsageError {
    InvalidShape,
    ComponentConflict,
    Overflow,
}

fn checked_detail_total(details: &[ModalityTokenCount]) -> Result<u32, GeminiUsageError> {
    details.iter().try_fold(0_u32, |total, detail| {
        let quantity = detail
            .token_count
            .and_then(|quantity| u32::try_from(quantity).ok())
            .ok_or(GeminiUsageError::InvalidShape)?;
        total
            .checked_add(quantity)
            .ok_or(GeminiUsageError::Overflow)
    })
}

fn checked_image_total(details: &[ModalityTokenCount]) -> Result<u32, GeminiUsageError> {
    details
        .iter()
        .filter(|detail| detail.modality == Modality::Image)
        .try_fold(0_u32, |total, detail| {
            let quantity = detail
                .token_count
                .and_then(|quantity| u32::try_from(quantity).ok())
                .ok_or(GeminiUsageError::InvalidShape)?;
            total
                .checked_add(quantity)
                .ok_or(GeminiUsageError::Overflow)
        })
}

fn exact_typed_image_total(
    details: &[ModalityTokenCount],
    parent: u32,
) -> Result<Option<u32>, GeminiUsageError> {
    if details.is_empty() {
        return Ok((parent == 0).then_some(0));
    }
    if checked_detail_total(details)? != parent {
        return Err(GeminiUsageError::ComponentConflict);
    }
    checked_image_total(details).map(Some)
}

pub(crate) fn gemini_usage_to_unified(
    usage: &GeminiUsageMetadata,
) -> Result<UnifiedUsage, GeminiUsageError> {
    let prompt_tokens = usage
        .prompt_token_count
        .and_then(|quantity| u32::try_from(quantity).ok())
        .ok_or(GeminiUsageError::InvalidShape)?;
    let total_tokens = usage
        .total_token_count
        .and_then(|quantity| u32::try_from(quantity).ok())
        .ok_or(GeminiUsageError::InvalidShape)?;
    let wire = |quantity: Option<u64>| {
        quantity.map_or(WireQuantity::Missing, |quantity| {
            i64::try_from(quantity).map_or(WireQuantity::Overflow, WireQuantity::Known)
        })
    };
    let (candidates, tool_use, thoughts) = resolve_gemini_components(
        i64::from(prompt_tokens),
        i64::from(total_tokens),
        wire(usage.candidates_token_count),
        wire(usage.tool_use_prompt_token_count),
        wire(usage.thoughts_token_count),
    )
    .map_err(|reason| match reason {
        UsageIssueReason::ArithmeticOverflow => GeminiUsageError::Overflow,
        _ => GeminiUsageError::ComponentConflict,
    })?;
    let candidates_tokens = candidates
        .quantity
        .and_then(|quantity| u32::try_from(quantity).ok())
        .ok_or(GeminiUsageError::InvalidShape)?;
    let tool_use_prompt_tokens = tool_use
        .quantity
        .and_then(|quantity| u32::try_from(quantity).ok())
        .ok_or(GeminiUsageError::InvalidShape)?;
    let thoughts_tokens = thoughts
        .quantity
        .and_then(|quantity| u32::try_from(quantity).ok())
        .ok_or(GeminiUsageError::InvalidShape)?;
    let cached_tokens = usage
        .cached_content_token_count
        .map(|quantity| u32::try_from(quantity).map_err(|_| GeminiUsageError::Overflow))
        .transpose()?;
    if cached_tokens.is_some_and(|cached| cached > prompt_tokens) {
        return Err(GeminiUsageError::ComponentConflict);
    }
    if let Some(cached) = cached_tokens
        && !usage.cache_tokens_details.is_empty()
        && checked_detail_total(&usage.cache_tokens_details)? != cached
    {
        return Err(GeminiUsageError::ComponentConflict);
    }

    let prompt_image_tokens = exact_typed_image_total(&usage.prompt_tokens_details, prompt_tokens)?;
    let tool_image_tokens = exact_typed_image_total(
        &usage.tool_use_prompt_tokens_details,
        tool_use_prompt_tokens,
    )?;
    let input_image_tokens = match (prompt_image_tokens, tool_image_tokens) {
        (Some(prompt), Some(tool)) => {
            Some(prompt.checked_add(tool).ok_or(GeminiUsageError::Overflow)?)
        }
        _ => None,
    };
    let output_image_tokens =
        exact_typed_image_total(&usage.candidates_tokens_details, candidates_tokens)?;

    let input_tokens = prompt_tokens
        .checked_add(tool_use_prompt_tokens)
        .ok_or(GeminiUsageError::Overflow)?;
    let output_tokens = candidates_tokens
        .checked_add(thoughts_tokens)
        .ok_or(GeminiUsageError::Overflow)?;
    let computed_total = input_tokens
        .checked_add(output_tokens)
        .ok_or(GeminiUsageError::Overflow)?;
    if computed_total != total_tokens {
        return Err(GeminiUsageError::ComponentConflict);
    }

    Ok(UnifiedUsage {
        input_tokens,
        output_tokens,
        total_tokens,
        input_image_tokens,
        output_image_tokens,
        cached_tokens,
        cache_write_tokens: None,
        reasoning_tokens: Some(thoughts_tokens),
    })
}

#[cfg(test)]
fn decode_gemini_usage(value: &Value) -> Result<UnifiedUsage, GeminiUsageError> {
    let usage = serde_json::from_value::<GeminiUsageMetadata>(value.clone())
        .map_err(|_| GeminiUsageError::InvalidShape)?;
    gemini_usage_to_unified(&usage)
}

pub(crate) fn unified_usage_to_gemini(usage: &UnifiedUsage) -> Option<GeminiUsageMetadata> {
    let reasoning_tokens = usage.reasoning_tokens?;
    let candidates_token_count = usage.output_tokens.checked_sub(reasoning_tokens)?;
    if usage.input_tokens.checked_add(usage.output_tokens)? != usage.total_tokens {
        return None;
    }

    Some(GeminiUsageMetadata {
        prompt_token_count: Some(u64::from(usage.input_tokens)),
        candidates_token_count: Some(u64::from(candidates_token_count)),
        total_token_count: Some(u64::from(usage.total_tokens)),
        thoughts_token_count: Some(u64::from(reasoning_tokens)),
        cached_content_token_count: usage.cached_tokens.map(u64::from),
        tool_use_prompt_token_count: None,
        prompt_tokens_details: Vec::new(),
        cache_tokens_details: Vec::new(),
        candidates_tokens_details: Vec::new(),
        tool_use_prompt_tokens_details: Vec::new(),
    })
}

#[cfg(test)]
fn gemini_usage_snapshot_regressed(previous: &UnifiedUsage, current: &UnifiedUsage) -> bool {
    current.input_tokens < previous.input_tokens
        || current.output_tokens < previous.output_tokens
        || current.total_tokens < previous.total_tokens
        || optional_regressed(previous.input_image_tokens, current.input_image_tokens)
        || optional_regressed(previous.output_image_tokens, current.output_image_tokens)
        || optional_regressed(previous.cached_tokens, current.cached_tokens)
        || optional_regressed(previous.reasoning_tokens, current.reasoning_tokens)
}

#[cfg(test)]
const fn optional_regressed(previous: Option<u32>, current: Option<u32>) -> bool {
    match (previous, current) {
        (Some(previous), Some(current)) => current < previous,
        (Some(previous), None) => previous > 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::domain::usage::UsageValue;

    fn strict_observation(usage: Value) -> UsageObservation {
        observe_gemini_usage(&json!({"usageMetadata": usage}), true)
            .unwrap()
            .expect("required Gemini Usage must yield an observation")
    }

    #[test]
    fn strict_usage_maps_official_equation_and_complete_modality_details() {
        let observed = strict_observation(json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "cachedContentTokenCount":3,
            "thoughtsTokenCount":2,
            "toolUsePromptTokenCount":1,
            "totalTokenCount":21,
            "promptTokensDetails":[
                {"modality":"TEXT","tokenCount":8},
                {"modality":"IMAGE","tokenCount":3}
            ],
            "cacheTokensDetails":[{"modality":"IMAGE","tokenCount":3}],
            "candidatesTokensDetails":[{"modality":"TEXT","tokenCount":7}],
            "toolUsePromptTokensDetails":[{"modality":"TEXT","tokenCount":1}]
        }));
        assert_eq!(
            observed.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(9, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            observed.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.meters().get(UsageMeter::TokenOutput),
            UsageValue::known(9, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            observed.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.details().get(UsageDetail::ImageInputTokens),
            UsageValue::known(3, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            observed.details().get(UsageDetail::ImageOutputTokens),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert!(observed.issues().is_empty());
    }

    #[test]
    fn strict_usage_derives_only_unique_missing_zero_components() {
        let explicit_zero = strict_observation(json!({
            "promptTokenCount":0,
            "candidatesTokenCount":0,
            "cachedContentTokenCount":0,
            "thoughtsTokenCount":0,
            "toolUsePromptTokenCount":0,
            "totalTokenCount":0
        }));
        assert_eq!(
            explicit_zero.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            explicit_zero.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::known(0, UsageEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            explicit_zero.meters().get(UsageMeter::TokenOutput),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            explicit_zero
                .details()
                .get(UsageDetail::ReasoningOutputTokens),
            UsageValue::known(0, UsageEvidenceSource::ProviderReported).unwrap(),
        );

        let unique_zero = strict_observation(json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "totalTokenCount":18
        }));
        assert_eq!(
            unique_zero.meters().get(UsageMeter::TokenOutput),
            UsageValue::known(7, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            unique_zero
                .details()
                .get(UsageDetail::ReasoningOutputTokens),
            UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert_eq!(
            unique_zero.meters().get(UsageMeter::TokenCacheRead),
            UsageValue::Unavailable,
        );

        let ambiguous = strict_observation(json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "cachedContentTokenCount":3,
            "totalTokenCount":20
        }));
        assert_eq!(
            ambiguous.meters().get(UsageMeter::TokenUncachedInput),
            UsageValue::Unavailable,
        );
        assert_eq!(
            ambiguous.meters().get(UsageMeter::TokenOutput),
            UsageValue::Unavailable,
        );
        assert_eq!(
            ambiguous.details().get(UsageDetail::ReasoningOutputTokens),
            UsageValue::Unavailable,
        );
    }

    #[test]
    fn strict_usage_never_guesses_image_distribution_from_partial_details() {
        let observed = strict_observation(json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "cachedContentTokenCount":3,
            "thoughtsTokenCount":0,
            "toolUsePromptTokenCount":0,
            "totalTokenCount":18,
            "promptTokensDetails":[{"modality":"IMAGE","tokenCount":2}],
            "cacheTokensDetails":[{"modality":"IMAGE","tokenCount":3}],
            "candidatesTokensDetails":[
                {"modality":"TEXT","tokenCount":5},
                {"modality":"IMAGE","tokenCount":2}
            ]
        }));
        assert_eq!(
            observed.details().get(UsageDetail::ImageInputTokens),
            UsageValue::Unavailable,
        );
        assert_eq!(
            observed.details().get(UsageDetail::ImageOutputTokens),
            UsageValue::known(2, UsageEvidenceSource::DerivedExact).unwrap(),
        );
        assert!(
            observed
                .issues()
                .iter()
                .any(|issue| issue.reason == UsageIssueReason::ComponentConflict)
        );
    }

    #[test]
    fn strict_usage_rejects_total_conflict_malformed_and_i64_overflow() {
        for (usage, reason) in [
            (
                json!({
                    "promptTokenCount":11,"candidatesTokenCount":7,
                    "thoughtsTokenCount":2,"toolUsePromptTokenCount":1,
                    "totalTokenCount":999
                }),
                UsageIssueReason::ComponentConflict,
            ),
            (
                json!({
                    "promptTokenCount":"eleven","candidatesTokenCount":7,
                    "totalTokenCount":18
                }),
                UsageIssueReason::MalformedValue,
            ),
            (
                json!({
                    "promptTokenCount":9223372036854775808_u64,
                    "candidatesTokenCount":0,"totalTokenCount":0
                }),
                UsageIssueReason::ArithmeticOverflow,
            ),
        ] {
            let observed = strict_observation(usage);
            assert!(
                observed.issues().iter().any(|issue| issue.reason == reason),
                "{reason:?}"
            );
            assert_eq!(
                observed.meters().get(UsageMeter::TokenOutput),
                UsageValue::Unavailable,
            );
        }
    }

    #[test]
    fn normalizes_inclusive_gemini_components_without_cache_or_reasoning_double_counting() {
        let usage = decode_gemini_usage(&json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "cachedContentTokenCount":3,
            "thoughtsTokenCount":2,
            "toolUsePromptTokenCount":1,
            "totalTokenCount":21,
            "promptTokensDetails":[
                {"modality":"TEXT","tokenCount":8},
                {"modality":"IMAGE","tokenCount":3}
            ],
            "cacheTokensDetails":[{"modality":"IMAGE","tokenCount":3}],
            "candidatesTokensDetails":[
                {"modality":"TEXT","tokenCount":5},
                {"modality":"IMAGE","tokenCount":2}
            ],
            "toolUsePromptTokensDetails":[{"modality":"TEXT","tokenCount":1}]
        }))
        .expect("Gemini usage should normalize");

        assert_eq!(usage.input_tokens, 12);
        assert_eq!(usage.output_tokens, 9);
        assert_eq!(usage.total_tokens, 21);
        assert_eq!(usage.input_image_tokens, Some(3));
        assert_eq!(usage.output_image_tokens, Some(2));
        assert_eq!(usage.cached_tokens, Some(3));
        assert_eq!(usage.reasoning_tokens, Some(2));
    }

    #[test]
    fn rejects_reported_total_mismatch_instead_of_choosing_components() {
        let usage = json!({
            "promptTokenCount":11,
            "candidatesTokenCount":7,
            "thoughtsTokenCount":2,
            "toolUsePromptTokenCount":1,
            "totalTokenCount":999,
            "promptTokensDetails":[
                {"modality":"TEXT","tokenCount":5},
                {"modality":"AUDIO","tokenCount":4},
                {"modality":"IMAGE","tokenCount":2}
            ],
            "candidatesTokensDetails":[
                {"modality":"VIDEO","tokenCount":5},
                {"modality":"IMAGE","tokenCount":2}
            ],
            "toolUsePromptTokensDetails":[{"modality":"DOCUMENT","tokenCount":1}]
        });
        assert_eq!(
            decode_gemini_usage(&usage),
            Err(GeminiUsageError::ComponentConflict)
        );
    }

    #[test]
    fn rejects_invalid_components_and_checked_overflow() {
        for value in [
            json!({"promptTokenCount":-1,"candidatesTokenCount":0,"totalTokenCount":0}),
            json!({"promptTokenCount":"1","candidatesTokenCount":0,"totalTokenCount":1}),
            json!({"promptTokenCount":1,"candidatesTokenCount":0,
                "cachedContentTokenCount":2,"totalTokenCount":1}),
            json!({"promptTokenCount":1,"candidatesTokenCount":0,"totalTokenCount":1,
                "promptTokensDetails":[{"modality":"IMAGE","tokenCount":2}]}),
        ] {
            assert!(decode_gemini_usage(&value).is_err(), "{value}");
        }

        let overflow = json!({
            "promptTokenCount":u32::MAX,
            "candidatesTokenCount":0,
            "toolUsePromptTokenCount":1,
            "totalTokenCount":u32::MAX
        });
        assert_eq!(
            decode_gemini_usage(&overflow),
            Err(GeminiUsageError::ComponentConflict)
        );
    }

    #[test]
    fn detects_cumulative_snapshot_regression() {
        let previous = UnifiedUsage {
            input_tokens: 12,
            output_tokens: 9,
            total_tokens: 21,
            cached_tokens: Some(3),
            reasoning_tokens: Some(2),
            ..Default::default()
        };
        assert!(!gemini_usage_snapshot_regressed(&previous, &previous));
        assert!(gemini_usage_snapshot_regressed(
            &previous,
            &UnifiedUsage {
                output_tokens: 8,
                ..previous.clone()
            }
        ));
    }
}
