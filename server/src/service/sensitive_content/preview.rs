//! Request-local preview. No persistence, artifact, usage or provider access.
use cyder_domain::sensitive_content::{
    CompiledPolicy, EvaluationStatus, FailureReason, PolicyDraft, PolicyError, PolicyWarning,
    ProcessingError, ProtectionStats, RuleSummary, SensitivePolicy, SensitiveText, TextLimits,
    limits::*,
};
use serde::Serialize;

use super::{SensitiveContentError, SensitiveContentService, policy};

#[derive(Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PreviewOutcome {
    Disabled,
    ProviderExcluded,
    Unmatched,
    Replaced,
    Blocked,
}

#[derive(Debug, Serialize)]
pub(crate) struct SensitivePreview {
    pub(crate) outcome: PreviewOutcome,
    pub(crate) status: EvaluationStatus,
    pub(crate) result_text: Option<SensitiveText>,
    pub(crate) restored_text: Option<SensitiveText>,
    pub(crate) candidates: u64,
    pub(crate) replacements: u64,
    pub(crate) mappings: u64,
    pub(crate) restorations: u64,
    pub(crate) rules: Vec<RuleSummary>,
    pub(crate) warnings: Vec<PolicyWarning>,
    pub(crate) failure_reason: Option<FailureReason>,
}
impl SensitivePreview {
    fn unchanged(
        outcome: PreviewOutcome,
        status: EvaluationStatus,
        text: SensitiveText,
        warnings: Vec<PolicyWarning>,
    ) -> Self {
        Self {
            outcome,
            status,
            restored_text: Some(text.clone()),
            result_text: Some(text),
            candidates: 0,
            replacements: 0,
            mappings: 0,
            restorations: 0,
            rules: Vec::new(),
            warnings,
            failure_reason: None,
        }
    }
}

impl SensitiveContentService {
    pub(crate) async fn preview(
        &self,
        text: SensitiveText,
        draft: PolicyDraft,
        provider_id: Option<i64>,
    ) -> Result<SensitivePreview, SensitiveContentError> {
        if provider_id.is_some_and(|id| id <= 0) {
            return Err(PolicyError::InvalidProviders.into());
        }
        if text.expose().len() > MAX_PREVIEW_INPUT_BYTES {
            return Err(ProcessingError::LimitExceeded(
                cyder_domain::sensitive_content::BudgetKind::InputBytes,
            )
            .into());
        }
        let cache = std::sync::Arc::clone(&self.cache);
        self.run_cpu(move |cancel| {
            let mut memory = cache.reserve(policy::draft_reservation(&draft)?)?;
            let (policy, warnings) = SensitivePolicy::from_draft(draft)?;
            if cancel.is_cancelled() {
                return Err(SensitiveContentError::Cancelled);
            }
            if !policy.is_enabled() {
                return Ok(SensitivePreview::unchanged(
                    PreviewOutcome::Disabled,
                    EvaluationStatus::Disabled,
                    text,
                    warnings,
                ));
            }
            if provider_id.is_some_and(|id| policy.excludes(id)) {
                return Ok(SensitivePreview::unchanged(
                    PreviewOutcome::ProviderExcluded,
                    EvaluationStatus::ProviderExcluded,
                    text,
                    warnings,
                ));
            }
            cache.resize(&mut memory, policy::reservation(&policy)?)?;
            let compiled = CompiledPolicy::compile(policy)?;
            let result = compiled.protect(
                &[text.expose()],
                TextLimits {
                    max_input_bytes: MAX_PREVIEW_INPUT_BYTES,
                    max_output_bytes: MAX_PREVIEW_OUTPUT_BYTES,
                },
                || cancel.is_cancelled(),
            );
            let (mut texts, restore_map, stats) = match result {
                Ok(result) => (result.texts, result.restore_map, result.stats),
                Err(failure) if failure.error == ProcessingError::Blocked => {
                    let ProtectionStats {
                        candidates,
                        replacements,
                        mappings,
                        rules,
                    } = failure.stats;
                    return Ok(SensitivePreview {
                        outcome: PreviewOutcome::Blocked,
                        status: EvaluationStatus::Blocked,
                        result_text: None,
                        restored_text: None,
                        candidates,
                        replacements,
                        mappings,
                        restorations: 0,
                        rules,
                        warnings,
                        failure_reason: Some(FailureReason::Blocked),
                    });
                }
                Err(failure) => return Err(failure.error.into()),
            };
            let result_text = texts.pop().flatten().unwrap_or(text);
            let restored =
                restore_map.restore(result_text.expose(), MAX_PREVIEW_OUTPUT_BYTES, || {
                    cancel.is_cancelled()
                })?;
            let restorations = restored.restorations;
            let restored_text = restored.text.unwrap_or_else(|| result_text.clone());
            let ProtectionStats {
                candidates,
                replacements,
                mappings,
                rules,
            } = stats;
            Ok(SensitivePreview {
                outcome: if replacements == 0 {
                    PreviewOutcome::Unmatched
                } else {
                    PreviewOutcome::Replaced
                },
                status: EvaluationStatus::Evaluated,
                result_text: Some(result_text),
                restored_text: Some(restored_text),
                candidates,
                replacements,
                mappings,
                restorations,
                rules,
                warnings,
                failure_reason: None,
            })
        })
        .await
    }
}
