use std::collections::BTreeSet;

use super::{OperationsComparisonPlan, StatisticsRange};
use crate::statistics::quality::{QUALITY_HISTOGRAM_VERSION, QUALITY_METRIC_DEFINITION_VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparisonDefinition {
    pub statistics_epoch: u16,
    pub quality_version: u16,
    pub histogram_version: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonProjectionState {
    Building,
    Lagging,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparisonCoverageInput {
    pub retained_from_ms: Option<i64>,
    pub projected_from_ms: Option<i64>,
    pub projected_through_ms: Option<i64>,
    pub state: ComparisonProjectionState,
    pub definition: Option<ComparisonDefinition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComparisonCoverageReason {
    PreviousUnavailable,
    RetainedHistoryMissing,
    ProjectionMissing,
    Building,
    Lagging,
    DefinitionUnknown,
    DefinitionMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparisonCoverageAssessment {
    pub comparable: bool,
    pub reasons: BTreeSet<ComparisonCoverageReason>,
    /// Calendar/DST durations can differ with otherwise complete coverage.
    pub length_differs: bool,
}

fn assess_range(
    range: StatisticsRange,
    input: ComparisonCoverageInput,
    reasons: &mut BTreeSet<ComparisonCoverageReason>,
) {
    if input
        .retained_from_ms
        .is_none_or(|start| start < 0 || start > range.start_ms)
    {
        reasons.insert(ComparisonCoverageReason::RetainedHistoryMissing);
    }
    if input
        .projected_from_ms
        .is_none_or(|start| start < 0 || start > range.start_ms)
        || input
            .projected_through_ms
            .is_none_or(|end| end < range.end_ms)
    {
        reasons.insert(ComparisonCoverageReason::ProjectionMissing);
    }
    match input.state {
        ComparisonProjectionState::Building => {
            reasons.insert(ComparisonCoverageReason::Building);
        }
        ComparisonProjectionState::Lagging => {
            reasons.insert(ComparisonCoverageReason::Lagging);
        }
        ComparisonProjectionState::Ready => {}
    }
    if input.definition.is_none_or(|d| {
        d.statistics_epoch == 0
            || d.quality_version != QUALITY_METRIC_DEFINITION_VERSION
            || d.histogram_version != QUALITY_HISTOGRAM_VERSION
    }) {
        reasons.insert(ComparisonCoverageReason::DefinitionUnknown);
    }
}

pub fn assess_comparison_coverage(
    plan: &OperationsComparisonPlan,
    current: ComparisonCoverageInput,
    previous: ComparisonCoverageInput,
) -> ComparisonCoverageAssessment {
    let mut reasons = BTreeSet::new();
    assess_range(plan.current, current, &mut reasons);
    if let Some(range) = plan.previous {
        assess_range(range, previous, &mut reasons);
    } else {
        reasons.insert(ComparisonCoverageReason::PreviousUnavailable);
    }
    if current.definition.is_some()
        && previous.definition.is_some()
        && current.definition != previous.definition
    {
        reasons.insert(ComparisonCoverageReason::DefinitionMismatch);
    }
    ComparisonCoverageAssessment {
        comparable: reasons.is_empty(),
        reasons,
        length_differs: plan.adjustments.length_differs,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedComparisonValue {
    pub negative: bool,
    pub magnitude: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparisonFraction {
    pub change: SignedComparisonValue,
    pub baseline: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonChangeUnavailable {
    IncompleteCoverage,
    MissingMetric,
    ZeroBaseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparisonChange {
    pub absolute: Option<SignedComparisonValue>,
    /// Exact signed ratio; multiply by 100 only for presentation.
    pub relative: Option<ComparisonFraction>,
    pub unavailable: Option<ComparisonChangeUnavailable>,
}

pub fn comparison_change(
    current: Option<u128>,
    previous: Option<u128>,
    coverage: &ComparisonCoverageAssessment,
) -> ComparisonChange {
    let unavailable = |reason| ComparisonChange {
        absolute: None,
        relative: None,
        unavailable: Some(reason),
    };
    if !coverage.comparable {
        return unavailable(ComparisonChangeUnavailable::IncompleteCoverage);
    }
    let (Some(current), Some(previous)) = (current, previous) else {
        return unavailable(ComparisonChangeUnavailable::MissingMetric);
    };
    let absolute = SignedComparisonValue {
        negative: current < previous,
        magnitude: current.abs_diff(previous),
    };
    if previous == 0 {
        return ComparisonChange {
            absolute: Some(absolute),
            relative: None,
            unavailable: Some(ComparisonChangeUnavailable::ZeroBaseline),
        };
    }
    ComparisonChange {
        absolute: Some(absolute),
        relative: Some(ComparisonFraction {
            change: absolute,
            baseline: previous,
        }),
        unavailable: None,
    }
}
