use super::super::StatisticsProjectionStatus;
use super::{integrity, invalid};
use crate::error::PersistenceError;
use cyder_domain::statistics::{
    MAX_STATISTICS_POINTS, MAX_STATISTICS_RANGE_DAYS, StatisticsRange,
    buckets::StatisticsBucket,
    comparison::{ComparisonCoverageAssessment, ComparisonCoverageInput, OperationsComparisonPlan},
    operations::*,
    quality::OperationsQualityTotals,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsPage {
    pub limit: i64,
    pub offset: i64,
}
impl Default for StatisticsOperationsPage {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}
impl StatisticsOperationsPage {
    pub(super) fn validate(self) -> Result<(), PersistenceError> {
        if !(1..=100).contains(&self.limit) || self.offset < 0 {
            return Err(invalid("page"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatisticsOperationsOrder {
    #[default]
    Requests,
    OutputTokens,
    Money,
}

#[derive(Clone, Debug)]
pub struct StatisticsOperationsQuery {
    /// Prepared by the pure comparison planner. Both periods share selection.
    pub plan: OperationsComparisonPlan,
    pub page: StatisticsOperationsPage,
    pub order: StatisticsOperationsOrder,
}

impl StatisticsOperationsQuery {
    pub(super) fn validate(&self) -> Result<(), PersistenceError> {
        if self.plan.current_buckets.len() + self.plan.previous_buckets.len()
            > MAX_STATISTICS_POINTS
        {
            return Err(invalid("both periods share the 1,000-point limit"));
        }
        self.plan
            .selection
            .validate()
            .map_err(|e| invalid(&e.to_string()))?;
        self.page.validate()?;
        validate_buckets(self.plan.current, &self.plan.current_buckets)?;
        match self.plan.previous {
            Some(range) => {
                if range.end_ms > self.plan.current.start_ms {
                    return Err(invalid("overlapping comparison periods"));
                }
                validate_buckets(range, &self.plan.previous_buckets)?;
            }
            None if self.plan.previous_buckets.is_empty() => {}
            None => return Err(invalid("previous buckets without a previous period")),
        }
        Ok(())
    }
}

fn validate_buckets(
    range: StatisticsRange,
    buckets: &[StatisticsBucket],
) -> Result<(), PersistenceError> {
    if range.start_ms < 0
        || range.end_ms < range.start_ms
        || range.end_ms - range.start_ms > MAX_STATISTICS_RANGE_DAYS * 86_400_000
        || buckets.len() > MAX_STATISTICS_POINTS
    {
        return Err(invalid("period range"));
    }
    if range.start_ms == range.end_ms {
        return if buckets.is_empty() {
            Ok(())
        } else {
            Err(invalid("empty period has buckets"))
        };
    }
    if buckets.first().is_none_or(|b| b.start_ms != range.start_ms)
        || buckets.last().is_none_or(|b| b.end_ms != range.end_ms)
        || buckets
            .iter()
            .any(|b| b.start_ms < 0 || b.end_ms <= b.start_ms)
        || buckets.windows(2).any(|b| b[0].end_ms != b[1].start_ms)
    {
        return Err(invalid("buckets must cover the exact half-open period"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsTotals {
    pub totals: OperationsTotals,
    pub quality: OperationsQualityTotals,
    pub wallet_usd: Option<OperationsMoneyTotals>,
    pub invalid_timing_count: u64,
    pub upstream_429_count: u64,
    pub upstream_availability_failure_count: u64,
}
impl StatisticsOperationsTotals {
    pub(super) fn empty(view: OperationsView) -> Self {
        Self {
            totals: OperationsTotals::empty(view),
            quality: OperationsQualityTotals::default(),
            wallet_usd: (view == OperationsView::Request).then(OperationsMoneyTotals::default),
            invalid_timing_count: 0,
            upstream_429_count: 0,
            upstream_availability_failure_count: 0,
        }
    }
    /// Merge disjoint periods/buckets. Model pages are never used as totals:
    /// COMPONENT parent participation overlaps across physical model groups.
    pub(super) fn merge(&mut self, other: &Self) -> Result<(), PersistenceError> {
        let mut next = self.clone();
        next.totals.merge(&other.totals).map_err(integrity)?;
        next.quality.merge(&other.quality).map_err(integrity)?;
        match (&mut next.wallet_usd, &other.wallet_usd) {
            (Some(a), Some(b)) => a.merge(b).map_err(integrity)?,
            (None, None) => {}
            _ => return Err(integrity("wallet visibility changed within a query")),
        }
        for (target, value) in [
            (&mut next.invalid_timing_count, other.invalid_timing_count),
            (&mut next.upstream_429_count, other.upstream_429_count),
            (
                &mut next.upstream_availability_failure_count,
                other.upstream_availability_failure_count,
            ),
        ] {
            *target = target
                .checked_add(value)
                .ok_or_else(|| integrity("quality coverage count overflow"))?;
        }
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsPeriod {
    pub range: StatisticsRange,
    pub projection: StatisticsProjectionStatus,
    pub coverage_complete: bool,
    pub coverage: ComparisonCoverageInput,
    pub totals: StatisticsOperationsTotals,
    pub trend: Vec<StatisticsOperationsTotals>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsModelRow {
    pub group: OperationsGroup,
    pub name: Option<String>,
    pub current: StatisticsOperationsTotals,
    pub previous: Option<StatisticsOperationsTotals>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsModelsPage {
    pub items: Vec<StatisticsOperationsModelRow>,
    pub total: i64,
    pub page: StatisticsOperationsPage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsSnapshot {
    /// Existing Dashboard context, read in the same transaction. These are
    /// unfiltered resource/lifetime counters, separate from period totals.
    pub resources: StatisticsOperationsResources,
    pub lifetime: crate::statistics::StatisticsLifetime,
    pub snapshot_revision: String,
    pub plan: OperationsComparisonPlan,
    pub comparison: ComparisonCoverageAssessment,
    pub current: StatisticsOperationsPeriod,
    pub previous: Option<StatisticsOperationsPeriod>,
    pub models: StatisticsOperationsModelsPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, diesel::QueryableByName)]
pub struct StatisticsOperationsResources {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub providers: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub models: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub users: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub enabled_users: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsOperationsOptionKind {
    User,
    Key,
    Physical,
    Primary,
    Logical,
    Provider,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsOption {
    pub id: i64,
    /// An observed frozen label; no current account/credential/catalog lookup.
    pub name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StatisticsOperationsOptionsQuery {
    pub range: StatisticsRange,
    pub selection: OperationsSelection,
    pub kind: StatisticsOperationsOptionKind,
    pub page: StatisticsOperationsPage,
    pub search: String,
}
impl StatisticsOperationsOptionsQuery {
    pub(super) fn validate(&self) -> Result<(), PersistenceError> {
        self.selection
            .validate()
            .map_err(|e| invalid(&e.to_string()))?;
        self.page.validate()?;
        if self.range.start_ms < 0
            || self.range.end_ms < self.range.start_ms
            || self.range.end_ms - self.range.start_ms > MAX_STATISTICS_RANGE_DAYS * 86_400_000
            || self.search.chars().count() > 128
        {
            return Err(invalid("historical option range/search"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsOperationsOptionsSnapshot {
    pub snapshot_revision: String,
    pub projection: StatisticsProjectionStatus,
    pub range: StatisticsRange,
    pub kind: StatisticsOperationsOptionKind,
    pub page: StatisticsOperationsPage,
    pub total: i64,
    pub items: Vec<StatisticsOperationsOption>,
}
