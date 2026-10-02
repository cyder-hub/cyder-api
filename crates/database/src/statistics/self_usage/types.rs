//! Personal read contracts. Subject identity is mandatory and never a filter.

use super::super::{StatisticsBucketRange, StatisticsProjectionStatus};
use crate::error::PersistenceError;
use cyder_domain::{
    enums::RequestOperation,
    statistics::self_statistics::{
        SelfStatisticsFilters, SelfStatisticsGroup, SelfStatisticsTotals,
    },
};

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
    pub(super) fn validate(self) -> Result<Self, PersistenceError> {
        if !(1..=100).contains(&self.limit) || self.offset < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid personal statistics page".into(),
            )));
        }
        Ok(self)
    }
}

#[derive(Clone, Debug)]
pub struct StatisticsSelfUsageQuery {
    pub user_id: i64,
    pub from_ms: i64,
    pub to_ms: i64,
    pub filters: SelfStatisticsFilters,
    pub buckets: Vec<StatisticsBucketRange>,
    pub physical_page: StatisticsSelfPage,
    pub logical_page: StatisticsSelfPage,
}

impl StatisticsSelfUsageQuery {
    pub(super) fn validate(&self) -> Result<(), PersistenceError> {
        if self.user_id <= 0
            || self.from_ms < 0
            || self.to_ms < self.from_ms
            || self.to_ms - self.from_ms > 32 * 86_400_000
            || self.buckets.len() > 1_000
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid personal statistics range".into(),
            )));
        }
        self.filters
            .validate()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        self.physical_page.validate()?;
        self.logical_page.validate()?;
        if self.from_ms == self.to_ms {
            if !self.buckets.is_empty() {
                return Err(PersistenceError::ParamInvalid(Some(
                    "an empty personal range has no display buckets".into(),
                )));
            }
        } else if self.buckets.is_empty()
            || self
                .buckets
                .first()
                .is_none_or(|bucket| bucket.start_ms != self.from_ms)
            || self
                .buckets
                .last()
                .is_none_or(|bucket| bucket.end_ms != self.to_ms)
            || self
                .buckets
                .iter()
                .any(|bucket| bucket.start_ms < 0 || bucket.end_ms <= bucket.start_ms)
            || self
                .buckets
                .windows(2)
                .any(|pair| pair[0].end_ms != pair[1].start_ms)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "personal statistics buckets do not cover the exact range".into(),
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfGroupRow {
    pub group: SelfStatisticsGroup,
    /// A frozen name only; direct/unknown groups are translated by the client.
    pub name: Option<String>,
    pub totals: SelfStatisticsTotals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfGroupsPage {
    pub items: Vec<StatisticsSelfGroupRow>,
    pub total: i64,
    pub page: StatisticsSelfPage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsSelfUsageSnapshot {
    pub projection: StatisticsProjectionStatus,
    pub snapshot_revision: String,
    /// Cold source scan and relevant personal families are complete. USD waits
    /// alone do not make the User wallet debit unavailable.
    pub coverage_complete: bool,
    pub wallet_currency: cyder_domain::credit::AccountCurrency,
    pub totals: SelfStatisticsTotals,
    pub trend: Vec<SelfStatisticsTotals>,
    pub physical: StatisticsSelfGroupsPage,
    pub logical: StatisticsSelfGroupsPage,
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
    pub(super) fn validate(&self) -> Result<(), PersistenceError> {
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
