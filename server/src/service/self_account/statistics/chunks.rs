//! Session-bound chunk plans. Each data block has one repository owner; time
//! resolution is pure and never consumes a fact-read slot.
use super::*;
use cyder_database::statistics::{
    StatisticsBucketRange, StatisticsSelfCurrentQuery, StatisticsSelfModelsQuery,
    StatisticsSelfRangeQuery,
    facts::{FactPersonalCurrent, FactPersonalModels, FactPersonalSummary},
};
use cyder_domain::statistics::{
    buckets::StatisticsBucket,
    comparison::{ComparisonAdjustments, ComparisonPreviousUnavailable},
    operations::OperationsRequestCounts,
    quality::QualityRatio,
    self_statistics::{
        SelfStatisticsGrouping, SelfStatisticsModelOrder, SelfStatisticsWalletTotals,
    },
    self_time::{SelfStatisticsTimePlan, SelfStatisticsTimePreset, SelfStatisticsTimeSelection},
    v22::{PersonalTotalsV22, RequestUsageTotalsV22},
};
mod response;
pub(crate) use response::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResolveInput {
    #[serde(default)]
    pub time: SelfStatisticsTimeSelection,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadInput {
    pub time: SelfStatisticsTimeSelection,
    pub as_of_ms: i64,
    #[serde(default)]
    pub filters: SelfStatisticsFilterInput,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelsInput {
    pub time: SelfStatisticsTimeSelection,
    pub as_of_ms: i64,
    #[serde(default)]
    pub filters: SelfStatisticsFilterInput,
    #[serde(default)]
    pub grouping: SelfStatisticsGrouping,
    #[serde(default)]
    pub order: SelfStatisticsModelOrder,
    #[serde(default)]
    pub page: SelfStatisticsPageInput,
}

#[derive(Clone, Debug)]
pub(crate) struct ReadPlan {
    pub time: SelfStatisticsTimePlan,
    pub filters: SelfStatisticsFilterInput,
    pub scope: StatisticsSelfRangeQuery,
}

impl ReadInput {
    pub(crate) fn plan(
        self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        now_ms: i64,
    ) -> Result<ReadPlan, SelfAccountError> {
        let time = SelfStatisticsTimePlan::at_anchor(self.time, timezone, self.as_of_ms, now_ms)
            .map_err(|_| SelfAccountError::Invalid)?;
        let scope = StatisticsSelfRangeQuery {
            user_id: subject.user_id(),
            range: time.current,
            filters: self.filters.domain()?,
        };
        Ok(ReadPlan {
            time,
            filters: self.filters,
            scope,
        })
    }
}

impl ReadPlan {
    pub(crate) fn previous_query(&self) -> Result<StatisticsSelfRangeQuery, SelfAccountError> {
        Ok(StatisticsSelfRangeQuery {
            range: self.time.previous.ok_or(SelfAccountError::Invalid)?,
            ..self.scope.clone()
        })
    }
}

impl ModelsInput {
    pub(crate) fn plan(
        self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        now_ms: i64,
    ) -> Result<(ReadPlan, StatisticsSelfModelsQuery), SelfAccountError> {
        let plan = ReadInput {
            time: self.time,
            as_of_ms: self.as_of_ms,
            filters: self.filters,
        }
        .plan(subject, timezone, now_ms)?;
        let query = StatisticsSelfModelsQuery {
            scope: plan.scope.clone(),
            grouping: self.grouping,
            order: self.order,
            page: self.page.database()?,
        };
        Ok((plan, query))
    }
}

pub(crate) fn resolve(
    input: ResolveInput,
    timezone: StatisticsTimezone,
    now_ms: i64,
) -> Result<ResolvedTime, SelfAccountError> {
    let time = SelfStatisticsTimePlan::resolve(input.time, timezone, now_ms)
        .map_err(|_| SelfAccountError::Invalid)?;
    Ok(ResolvedTime::from(&time))
}

fn unavailable(error: cyder_database::error::PersistenceError) -> SelfAccountError {
    crate::warn_event!(
        "self_statistics.block_unavailable",
        failure_reason = error.to_string()
    );
    SelfAccountError::Unavailable
}

impl SelfAccountService {
    pub(crate) async fn statistics_today(
        &self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
    ) -> Result<Today, SelfAccountError> {
        let time = SelfStatisticsTimePlan::at_anchor(
            SelfStatisticsTimeSelection::Preset {
                preset: SelfStatisticsTimePreset::Today,
            },
            timezone,
            as_of_ms,
            as_of_ms,
        )
        .map_err(|_| SelfAccountError::Invalid)?;
        let value = StatisticsRepository::personal_facts_today(
            &self.database,
            subject.user_id(),
            time.current,
        )
        .await
        .map_err(unavailable)?;
        response::today(value, timezone, as_of_ms)
    }

    pub(crate) async fn statistics_lifetime(
        &self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
    ) -> Result<Lifetime, SelfAccountError> {
        let value = StatisticsRepository::personal_facts_lifetime(
            &self.database,
            subject.user_id(),
            as_of_ms,
        )
        .await
        .map_err(unavailable)?;
        response::lifetime(value, timezone, as_of_ms)
    }

    pub(crate) async fn statistics_current(
        &self,
        plan: ReadPlan,
    ) -> Result<Current, SelfAccountError> {
        let query = StatisticsSelfCurrentQuery {
            scope: plan.scope.clone(),
            buckets: plan
                .time
                .current_buckets
                .iter()
                .map(|b| StatisticsBucketRange {
                    start_ms: b.start_ms,
                    end_ms: b.end_ms,
                })
                .collect(),
        };
        let value = StatisticsRepository::personal_facts_current(&self.database, query)
            .await
            .map_err(unavailable)?;
        response::current(plan, value)
    }

    pub(crate) async fn statistics_previous(
        &self,
        plan: ReadPlan,
    ) -> Result<Previous, SelfAccountError> {
        let query = plan.previous_query()?;
        let value = StatisticsRepository::personal_facts_previous(&self.database, query)
            .await
            .map_err(unavailable)?;
        response::previous(plan, value)
    }

    pub(crate) async fn statistics_models(
        &self,
        plan: ReadPlan,
        query: StatisticsSelfModelsQuery,
    ) -> Result<Models, SelfAccountError> {
        let grouping = query.grouping;
        let order = query.order;
        let value = StatisticsRepository::personal_facts_models(&self.database, query)
            .await
            .map_err(unavailable)?;
        response::models(plan, grouping, order, value)
    }
}
