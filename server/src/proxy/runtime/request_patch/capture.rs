use super::*;
use cyder_domain::{request_evidence::facts::*, request_patch::RequestPatchApplicability};

fn invalid() -> DiagnosticValidationError {
    DiagnosticValidationError {
        field: "patch",
        reason: "invalid frozen Patch reference",
    }
}
fn reference(version: i64, ordinal: u16) -> Result<PatchRuleReference, DiagnosticValidationError> {
    if !(1..=cyder_domain::payload::MAX_REQUEST_PATCH_RULES).contains(&usize::from(ordinal)) {
        return Err(invalid());
    }
    Ok(PatchRuleReference {
        version_id: FactId::try_new(version).map_err(|_| invalid())?,
        rule_ordinal: ordinal,
    })
}

/// Capture the full evaluator output before the separate diagnostic event budget.
pub(super) fn capture(
    trace: &RuntimeRequestPatchTrace,
) -> Result<PatchEvidence, DiagnosticValidationError> {
    let versions = trace
        .layers
        .iter()
        .filter_map(|l| l.version_id)
        .map(|id| FactId::try_new(id).map_err(|_| invalid()))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    if versions.len() > MAX_PATCH_VERSIONS {
        return Err(invalid());
    }
    let planned = trace
        .applied_rules
        .iter()
        .map(|r| {
            let (_, version, _) = runtime_patch_source_identity(&r.source);
            reference(version, r.source_rule_ordinal.ok_or_else(invalid)?)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if planned.len() > MAX_PATCH_RULES {
        return Err(invalid());
    }
    let overrides = trace
        .explain
        .iter()
        .filter(|e| e.status == RequestPatchExplainStatus::Overridden)
        .map(|e| {
            let higher = e.effective_rule.ok_or_else(invalid)?;
            Ok(PatchRelation {
                lower: reference(e.rule.version_id, e.rule.ordinal)?,
                higher: reference(higher.version_id, higher.rule_ordinal)?,
            })
        })
        .collect::<Result<Vec<_>, DiagnosticValidationError>>()?;
    let conflicts = trace
        .conflicts
        .iter()
        .map(|c| {
            let (_, lower, _) = runtime_patch_source_identity(&c.lower_priority_source);
            let (_, higher, _) = runtime_patch_source_identity(&c.higher_priority_source);
            Ok(PatchRelation {
                lower: reference(lower, c.lower_priority_rule_ordinal)?,
                higher: reference(higher, c.higher_priority_rule_ordinal)?,
            })
        })
        .collect::<Result<Vec<_>, DiagnosticValidationError>>()?;
    let issue = (!trace.executable).then_some(PatchEvaluationIssue {
        code: match trace.applicability {
            RequestPatchApplicability::UnsupportedRequestContract => {
                PatchEvaluationIssueCode::UnsupportedRequestContract
            }
            RequestPatchApplicability::DuplicateScope => PatchEvaluationIssueCode::DuplicateScope,
            RequestPatchApplicability::InvalidRules => PatchEvaluationIssueCode::InvalidRules,
            RequestPatchApplicability::Applicable if trace.has_conflicts => {
                PatchEvaluationIssueCode::Conflict
            }
            RequestPatchApplicability::Applicable => PatchEvaluationIssueCode::InvalidRules,
        },
        rule: None,
    });
    Ok(PatchEvidence {
        version_ids: versions.into_iter().collect(),
        result: if trace.executable && planned.is_empty() {
            PatchApplicationResult::NotNeeded
        } else {
            PatchApplicationResult::NotApplied
        },
        planned_rules: trace.executable.then_some(planned),
        evaluation_issue: issue,
        overrides,
        conflicts,
        failed_rule: None,
    })
}
