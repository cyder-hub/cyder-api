//! Fixed personal ranges and safe DTOs. The controller authorizes before the
//! independent read executor; this adapter does not own another query budget.

use cyder_database::statistics::{
    StatisticsBucketRange, StatisticsRepository, StatisticsSelfHistoryOptionsQuery,
    StatisticsSelfOptionIdentity, StatisticsSelfOptionKind, StatisticsSelfPage,
    StatisticsSelfUsageQuery,
};
use cyder_domain::{
    enums::RequestOperation,
    statistics::{
        StatisticsGranularity, StatisticsRange, StatisticsTimezone,
        self_statistics::{SelfStatisticsFilters, SelfStatisticsModelFilter, SelfStatisticsPreset},
    },
};
use serde::{Deserialize, Serialize};

use super::{SelfAccountError, SelfAccountService, SelfSubject};
use crate::service::metrics::statistics::{StatisticsBucket, plan_display_buckets};

mod response;
pub(crate) use response::{SelfStatisticsContext, SelfStatisticsUsage};

fn today() -> SelfStatisticsPreset {
    SelfStatisticsPreset::Today
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub(crate) enum SelfModelFilterInput {
    Physical {
        #[serde(with = "positive_id")]
        id: i64,
    },
    Logical {
        #[serde(with = "positive_id")]
        id: i64,
    },
}

mod positive_id {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(value: &i64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse::<i64>()
            .ok()
            .filter(|id| *id > 0 && id.to_string() == text)
            .ok_or_else(|| D::Error::custom("expected a canonical positive ID string"))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelfStatisticsFilterInput {
    pub model: Option<SelfModelFilterInput>,
    pub api_key_id: Option<String>,
    pub operation: Option<RequestOperation>,
}

impl SelfStatisticsFilterInput {
    fn domain(&self) -> Result<SelfStatisticsFilters, SelfAccountError> {
        let api_key_id = self
            .api_key_id
            .as_ref()
            .map(|text| {
                text.parse::<i64>()
                    .ok()
                    .filter(|id| *id > 0 && id.to_string() == *text)
                    .ok_or(SelfAccountError::Invalid)
            })
            .transpose()?;
        Ok(SelfStatisticsFilters {
            model: self.model.map(|model| match model {
                SelfModelFilterInput::Physical { id } => SelfStatisticsModelFilter::Physical { id },
                SelfModelFilterInput::Logical { id } => SelfStatisticsModelFilter::Logical { id },
            }),
            api_key_id,
            operation: self.operation,
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SelfStatisticsPageInput {
    pub limit: i64,
    pub offset: i64,
}

impl Default for SelfStatisticsPageInput {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}

impl SelfStatisticsPageInput {
    fn database(self) -> Result<StatisticsSelfPage, SelfAccountError> {
        if !(1..=100).contains(&self.limit) || self.offset < 0 {
            return Err(SelfAccountError::Invalid);
        }
        Ok(StatisticsSelfPage {
            limit: self.limit,
            offset: self.offset,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelfStatisticsUsageInput {
    #[serde(default = "today")]
    pub preset: SelfStatisticsPreset,
    #[serde(default)]
    pub filters: SelfStatisticsFilterInput,
    #[serde(default)]
    pub physical_page: SelfStatisticsPageInput,
    #[serde(default)]
    pub logical_page: SelfStatisticsPageInput,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SelfStatisticsContextKind {
    #[default]
    Physical,
    Logical,
    ApiKey,
    Operation,
}

impl From<SelfStatisticsContextKind> for StatisticsSelfOptionKind {
    fn from(kind: SelfStatisticsContextKind) -> Self {
        match kind {
            SelfStatisticsContextKind::Physical => Self::Physical,
            SelfStatisticsContextKind::Logical => Self::Logical,
            SelfStatisticsContextKind::ApiKey => Self::ApiKey,
            SelfStatisticsContextKind::Operation => Self::Operation,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelfStatisticsContextInput {
    #[serde(default = "today")]
    pub preset: SelfStatisticsPreset,
    #[serde(default)]
    pub kind: SelfStatisticsContextKind,
    #[serde(default)]
    pub search: String,
    #[serde(default = "context_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn context_limit() -> i64 {
    20
}

pub(crate) struct SelfStatisticsPlan {
    input: SelfStatisticsUsageInput,
    timezone: StatisticsTimezone,
    as_of_ms: i64,
    range: StatisticsRange,
    granularity: StatisticsGranularity,
    buckets: Vec<StatisticsBucket>,
    query: StatisticsSelfUsageQuery,
}

impl SelfStatisticsPlan {
    pub(crate) fn resolve(
        subject: &SelfSubject,
        input: SelfStatisticsUsageInput,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
    ) -> Result<Self, SelfAccountError> {
        let range = input
            .preset
            .resolve(timezone, as_of_ms)
            .map_err(|_| SelfAccountError::Invalid)?;
        let granularity = StatisticsGranularity::for_range(range);
        let buckets = plan_display_buckets(range, timezone, granularity)
            .map_err(|_| SelfAccountError::Invalid)?;
        let query = StatisticsSelfUsageQuery {
            user_id: subject.user_id(),
            from_ms: range.start_ms,
            to_ms: range.end_ms,
            filters: input.filters.domain()?,
            buckets: buckets
                .iter()
                .map(|b| StatisticsBucketRange {
                    start_ms: b.start_ms,
                    end_ms: b.end_ms,
                })
                .collect(),
            physical_page: input.physical_page.database()?,
            logical_page: input.logical_page.database()?,
        };
        Ok(Self {
            input,
            timezone,
            as_of_ms,
            range,
            granularity,
            buckets,
            query,
        })
    }
}

pub(crate) struct SelfStatisticsContextPlan {
    input: SelfStatisticsContextInput,
    timezone: StatisticsTimezone,
    as_of_ms: i64,
    range: StatisticsRange,
    query: StatisticsSelfHistoryOptionsQuery,
}

impl SelfStatisticsContextPlan {
    pub(crate) fn resolve(
        subject: &SelfSubject,
        input: SelfStatisticsContextInput,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
    ) -> Result<Self, SelfAccountError> {
        let range = input
            .preset
            .resolve(timezone, as_of_ms)
            .map_err(|_| SelfAccountError::Invalid)?;
        if input.search.len() > 100 {
            return Err(SelfAccountError::Invalid);
        }
        let page = SelfStatisticsPageInput {
            limit: input.limit,
            offset: input.offset,
        }
        .database()?;
        let query = StatisticsSelfHistoryOptionsQuery {
            user_id: subject.user_id(),
            from_ms: range.start_ms,
            to_ms: range.end_ms,
            kind: input.kind.into(),
            search: input.search.clone(),
            page,
        };
        Ok(Self {
            input,
            timezone,
            as_of_ms,
            range,
            query,
        })
    }
}

impl SelfAccountService {
    pub(crate) async fn usage_statistics(
        &self,
        plan: SelfStatisticsPlan,
    ) -> Result<SelfStatisticsUsage, SelfAccountError> {
        crate::service::performance_log::trace::describe_query(
            u64::try_from(plan.query.to_ms - plan.query.from_ms).ok(),
            1,
            u32::try_from(plan.query.physical_page.limit).ok(),
        );
        let snapshot =
            StatisticsRepository::personal_facts_usage(&self.database, plan.query.clone())
                .await
                .map_err(|error| {
                    crate::warn_event!(
                        "self_statistics.usage_unavailable",
                        user_id = plan.query.user_id,
                        failure_reason = error.to_string()
                    );
                    SelfAccountError::Unavailable
                })?;
        crate::service::performance_log::trace::describe_rows(
            snapshot
                .physical
                .items
                .len()
                .saturating_add(snapshot.logical.items.len()) as u64,
        );
        let _serialization = cyder_database::runtime::observation::DatabaseObservationScope::phase(
            cyder_database::runtime::observation::DatabaseObservationPhase::SourceAssembly,
        );
        response::usage(plan, snapshot)
    }

    pub(crate) async fn statistics_context(
        &self,
        plan: SelfStatisticsContextPlan,
    ) -> Result<SelfStatisticsContext, SelfAccountError> {
        let options = StatisticsRepository::personal_facts_history_options(
            &self.database,
            plan.query.clone(),
        )
        .await
        .map_err(|error| {
            crate::warn_event!(
                "self_statistics.context_unavailable",
                user_id = plan.query.user_id,
                failure_reason = error.to_string()
            );
            SelfAccountError::Unavailable
        })?;
        Ok(response::context(plan, options))
    }
}

#[cfg(test)]
mod tests;
