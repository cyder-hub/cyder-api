use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComparisonCoverageReason {
    PreviousUnavailable,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComparisonCoverageAssessment {
    pub comparable: bool,
    pub reasons: BTreeSet<ComparisonCoverageReason>,
    /// Calendar/DST periods can have different lengths.
    pub length_differs: bool,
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
