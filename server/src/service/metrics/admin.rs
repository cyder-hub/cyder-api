//! Each management block owns a fresh read on the shared bounded executor.
use super::{MetricsService, admin_time::AdminTimeInput};
use crate::service::query_read::QueryReadError;
use cyder_database::statistics::StatisticsRepository;
use cyder_domain::statistics::{
    StatisticsTimezone,
    admin_time::{AdminStatisticsPreset, AdminStatisticsTimeError, AdminStatisticsTimeSelection},
    operations::OperationsView,
};
use serde_json::Value;
use std::sync::Arc;
mod input;
mod response;
#[cfg(test)]
mod tests;
pub(crate) use input::*;

#[derive(Debug)]
pub(crate) enum AdminStatisticsError {
    Invalid(String),
    Time(AdminStatisticsTimeError),
    Read(QueryReadError),
}
impl From<QueryReadError> for AdminStatisticsError {
    fn from(value: QueryReadError) -> Self {
        Self::Read(value)
    }
}
impl MetricsService {
    pub(crate) async fn admin_statistics_block(
        self: &Arc<Self>,
        block: AdminBlock,
        input: AdminFactsInput,
        timezone: StatisticsTimezone,
        now: i64,
    ) -> Result<Arc<Value>, AdminStatisticsError> {
        let scope = input.scope(block, timezone, now)?;
        let model = if block == AdminBlock::Models {
            Some(input.models(scope.clone())?)
        } else {
            None
        };
        let options = if block == AdminBlock::Options {
            Some(input.options(&scope)?)
        } else {
            None
        };
        crate::service::performance_log::trace::describe_query(
            u64::try_from(scope.time.current.span_ms()).ok(),
            response::filter_mask(scope.filters),
            model
                .as_ref()
                .and_then(|q| u32::try_from(q.page.limit).ok()),
        );
        let owner = Arc::clone(self);
        self.read_statistics(move || async move {
            match block {
                AdminBlock::Current => {
                    let value =
                        StatisticsRepository::admin_current(owner.database(), scope.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                    response::current(&scope, value)
                }
                AdminBlock::Previous => {
                    let value =
                        StatisticsRepository::admin_previous(owner.database(), scope.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                    response::period(&scope, value)
                }
                AdminBlock::Models => {
                    let query = model.expect("validated model block");
                    let grouping = query.grouping;
                    let value = StatisticsRepository::admin_models(owner.database(), query)
                        .await
                        .map_err(|e| e.to_string())?;
                    crate::service::performance_log::trace::describe_rows(value.rows.len() as u64);
                    response::models(&scope, grouping, value)
                }
                AdminBlock::Analysis => {
                    let quality =
                        StatisticsRepository::admin_analysis(owner.database(), scope.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                    response::analysis(&scope, quality)
                }
                AdminBlock::Options => {
                    let value = StatisticsRepository::operations_facts_options(
                        owner.database(),
                        options.expect("validated option block"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    response::options(&scope, value)
                }
            }
        })
        .await
        .map_err(Into::into)
    }
    pub(crate) async fn admin_statistics_overview(
        self: &Arc<Self>,
    ) -> Result<Arc<Value>, AdminStatisticsError> {
        let owner = Arc::clone(self);
        self.read_statistics(move || async move {
            let value = StatisticsRepository::admin_overview(owner.database())
                .await
                .map_err(|e| e.to_string())?;
            response::overview(value)
        })
        .await
        .map_err(Into::into)
    }
    pub(crate) async fn admin_statistics_home(
        self: &Arc<Self>,
        today: bool,
        input: AdminHomeInput,
        timezone: StatisticsTimezone,
        now: i64,
    ) -> Result<Arc<Value>, AdminStatisticsError> {
        let anchor = input.anchor(now)?;
        let time = if today {
            Some(
                AdminTimeInput {
                    time: AdminStatisticsTimeSelection::Preset {
                        preset: AdminStatisticsPreset::Today,
                    },
                    as_of_ms: Some(anchor),
                }
                .resolve(timezone, now)
                .map_err(AdminStatisticsError::Time)?,
            )
        } else {
            None
        };
        let owner = Arc::clone(self);
        self.read_statistics(move || async move {
            let value = if let Some(time) = &time {
                StatisticsRepository::admin_today(
                    owner.database(),
                    cyder_database::statistics::facts::StatisticsAdminScope {
                        time: time.clone(),
                        view: OperationsView::Request,
                        filters: Default::default(),
                    },
                )
                .await
            } else {
                StatisticsRepository::admin_lifetime(owner.database(), anchor).await
            }
            .map_err(|e| e.to_string())?;
            response::home(anchor, time.map(|t| t.current), value)
        })
        .await
        .map_err(Into::into)
    }
}
