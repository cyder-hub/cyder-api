use super::*;
pub(in crate::transform) fn observe_bytes(
    profile: WireUsageProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage_bytes(profile, body, required)
}

pub(in crate::transform) fn observe_value(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage(profile, body, required)
}

pub(super) fn gemini_duplicate_fields(raw: &[u8]) -> Vec<F> {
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
    let Some(root) = pairs(raw) else {
        return Vec::new();
    };
    let usage = values(&root, "usageMetadata");
    if usage.len() > 1 {
        return tokens(WireUsageProfile::CliproxyapiGeminiConversation);
    }
    let Some(usage) = usage
        .first()
        .and_then(|usage| pairs(usage.get().as_bytes()))
    else {
        return Vec::new();
    };
    let input = [F::Meter(M::TokenUncachedInput), F::Meter(M::TokenCacheRead)];
    let output = [
        F::Meter(M::TokenOutput),
        F::Detail(D::ReasoningOutputTokens),
    ];
    let all = tokens(WireUsageProfile::CliproxyapiGeminiConversation);
    let mut conflicts = Vec::new();
    for (field, affected) in [
        ("promptTokenCount", input.as_slice()),
        ("cachedContentTokenCount", input.as_slice()),
        ("candidatesTokenCount", output.as_slice()),
        ("thoughtsTokenCount", output.as_slice()),
        ("toolUsePromptTokenCount", all.as_slice()),
        ("totalTokenCount", all.as_slice()),
    ] {
        if values(&usage, field).len() > 1 {
            conflicts.extend_from_slice(affected);
        }
    }
    F::ALL
        .into_iter()
        .filter(|field| conflicts.contains(field))
        .collect()
}

#[cfg(test)]
mod tests;
