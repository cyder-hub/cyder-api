use thiserror::Error;

use super::FailureReason;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetKind {
    InputBytes,
    OutputBytes,
    Candidates,
    Mappings,
    MappingBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ProcessingError {
    #[error("sensitive content blocked")]
    Blocked,
    #[error("sensitive content rules overlap without containment")]
    RuleConflict,
    #[error("different originals share a replacement target")]
    ReplacementCollision,
    #[error("sensitive content budget exceeded")]
    LimitExceeded(BudgetKind),
    #[error("sensitive content processing cancelled")]
    Cancelled,
    #[error("sensitive content matcher could not be built")]
    MatcherUnavailable,
    #[error("sensitive content internal consistency failed")]
    Internal,
}
impl ProcessingError {
    pub const fn failure_reason(self) -> Option<FailureReason> {
        Some(match self {
            Self::Blocked => FailureReason::Blocked,
            Self::RuleConflict => FailureReason::RuleConflict,
            Self::ReplacementCollision => FailureReason::ReplacementCollision,
            Self::LimitExceeded(_) => FailureReason::LimitExceeded,
            Self::Cancelled => return None,
            Self::MatcherUnavailable | Self::Internal => FailureReason::ProcessingFailed,
        })
    }
}

pub(crate) fn check_cancelled(cancelled: &impl Fn() -> bool) -> Result<(), ProcessingError> {
    if cancelled() {
        Err(ProcessingError::Cancelled)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub start: usize,
    pub end: usize,
    pub rule: usize,
    pub priority: usize,
}

/// Larger intervals suppress contained intervals; equal intervals prefer exact
/// rules and then the catalog's stable order. Crossings are never merged.
pub(crate) fn resolve(mut candidates: Vec<Candidate>) -> Result<Vec<Candidate>, ProcessingError> {
    candidates.sort_unstable_by_key(|c| (c.start, std::cmp::Reverse(c.end), c.priority));
    let mut selected: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        if let Some(previous) = selected.last() {
            if candidate.start < previous.end {
                if candidate.end <= previous.end {
                    continue;
                }
                return Err(ProcessingError::RuleConflict);
            }
        }
        selected.push(candidate);
    }
    Ok(selected)
}
