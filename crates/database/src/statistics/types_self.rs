//! Personal read contracts. Subject identity is mandatory and never a filter.

use super::StatisticsBucketRange;
use crate::error::PersistenceError;
use cyder_domain::{
    enums::RequestOperation,
    statistics::StatisticsRange,
    statistics::self_statistics::{
        SelfStatisticsFilters, SelfStatisticsGroup, SelfStatisticsGrouping,
        SelfStatisticsModelOrder,
    },
    statistics::v22::PersonalTotalsV22 as SelfStatisticsTotals,
};

#[derive(Clone, Debug)]
pub struct StatisticsSelfRangeQuery {
    pub user_id: i64,
    pub range: StatisticsRange,
    pub filters: SelfStatisticsFilters,
}

impl StatisticsSelfRangeQuery {
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
        if self.user_id <= 0
            || self.range.start_ms < 0
            || self.range.end_ms < self.range.start_ms
            || self.range.end_ms - self.range.start_ms > 32 * 86_400_000
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid personal statistics range".into(),
            )));
        }
        self.filters
            .validate()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct StatisticsSelfCurrentQuery {
    pub scope: StatisticsSelfRangeQuery,
    pub buckets: Vec<StatisticsBucketRange>,
}

#[derive(Clone, Debug)]
pub struct StatisticsSelfModelsQuery {
    pub scope: StatisticsSelfRangeQuery,
    pub grouping: SelfStatisticsGrouping,
    pub order: SelfStatisticsModelOrder,
    pub page: StatisticsSelfPage,
}

impl StatisticsSelfModelsQuery {
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
        self.scope.validate()?;
        self.page.validate()?;
        Ok(())
    }
}

impl StatisticsSelfCurrentQuery {
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
        self.scope.validate()?;
        validate_buckets(self.scope.range, &self.buckets)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsSelfPage {
    pub limit: i64,
    pub offset: i64,
}

impl Default for StatisticsSelfPage {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}

impl StatisticsSelfPage {
    pub(in crate::statistics) fn validate(self) -> Result<Self, PersistenceError> {
        if !(1..=100).contains(&self.limit) || self.offset < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid personal statistics page".into(),
            )));
        }
        Ok(self)
    }
}

fn validate_buckets(
    range: StatisticsRange,
    buckets: &[StatisticsBucketRange],
) -> Result<(), PersistenceError> {
    if buckets.len() > 1_000 {
        return Err(PersistenceError::ParamInvalid(Some(
            "too many personal statistics buckets".into(),
        )));
    }
    if range.start_ms == range.end_ms {
        if !buckets.is_empty() {
            return Err(PersistenceError::ParamInvalid(Some(
                "an empty personal range has no display buckets".into(),
            )));
        }
    } else if buckets.is_empty()
        || buckets
            .first()
            .is_none_or(|bucket| bucket.start_ms != range.start_ms)
        || buckets
            .last()
            .is_none_or(|bucket| bucket.end_ms != range.end_ms)
        || buckets
            .iter()
            .any(|bucket| bucket.start_ms < 0 || bucket.end_ms <= bucket.start_ms)
        || buckets
            .windows(2)
            .any(|pair| pair[0].end_ms != pair[1].start_ms)
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "personal statistics buckets do not cover the exact range".into(),
        )));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfGroupRow {
    pub group: SelfStatisticsGroup,
    /// Historical model name, prefixed by Provider for physical groups.
    /// Direct/unknown groups are translated by the client.
    pub name: Option<String>,
    pub totals: SelfStatisticsTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfGroupsPage {
    pub items: Vec<StatisticsSelfGroupRow>,
    pub total: i64,
    pub page: StatisticsSelfPage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsSelfOptionKind {
    Physical,
    Logical,
    ApiKey,
    Operation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatisticsSelfOptionIdentity {
    Physical(i64),
    Logical(i64),
    ApiKey(i64),
    Operation(RequestOperation),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfHistoryOption {
    pub identity: StatisticsSelfOptionIdentity,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfHistoryOptionsPage {
    pub items: Vec<StatisticsSelfHistoryOption>,
    pub total: i64,
    pub page: StatisticsSelfPage,
}

#[derive(Clone, Debug)]
pub struct StatisticsSelfHistoryOptionsQuery {
    pub user_id: i64,
    pub from_ms: i64,
    pub to_ms: i64,
    pub kind: StatisticsSelfOptionKind,
    pub search: String,
    pub page: StatisticsSelfPage,
}

impl StatisticsSelfHistoryOptionsQuery {
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
        if self.user_id <= 0
            || self.from_ms < 0
            || self.to_ms < self.from_ms
            || self.to_ms - self.from_ms > 32 * 86_400_000
            || self.search.len() > 100
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid personal historical option query".into(),
            )));
        }
        self.page.validate()?;
        Ok(())
    }
}
