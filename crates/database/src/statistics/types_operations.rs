fn invalid(message: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(message.into()))
}
use crate::error::PersistenceError;
use cyder_domain::statistics::{
    MAX_STATISTICS_POINTS, MAX_STATISTICS_RANGE_DAYS, StatisticsRange, buckets::StatisticsBucket,
    comparison::OperationsComparisonPlan, operations::*, quality::OperationsQualityTotals,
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
    pub(in crate::statistics) fn validate(self) -> Result<(), PersistenceError> {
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
    pub include_usage_details: bool,
}

impl StatisticsOperationsQuery {
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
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

pub(in crate::statistics) fn validate_buckets(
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

pub use super::facts::FactTotals as StatisticsOperationsTotals;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, diesel::QueryableByName)]
pub struct StatisticsOperationsResources {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub providers: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub models: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub logical_models: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub rate_cards: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    pub user_groups: i64,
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
    /// Key/Provider labels use their current roots; model labels remain historical.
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
    pub(in crate::statistics) fn validate(&self) -> Result<(), PersistenceError> {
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
