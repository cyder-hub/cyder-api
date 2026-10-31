use super::{AdminStatisticsDefinition, AdminStatisticsError};
use crate::service::metrics::admin_time::AdminTimeInput;
use cyder_database::statistics::{
    StatisticsOperationsOptionKind, StatisticsOperationsOptionsQuery, StatisticsOperationsPage,
    facts::{FactRankMetricV24, StatisticsAdminModelsQueryV24, StatisticsAdminScopeV24},
};
use cyder_domain::statistics::{
    StatisticsTimezone,
    admin_time::{AdminStatisticsTimeError, AdminStatisticsTimeSelection},
    operations::*,
    v24::StatisticsGroupingV24,
};
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdminBlock {
    Current,
    Previous,
    Models,
    Analysis,
    Options,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct PageInput {
    pub limit: i64,
    pub offset: i64,
}
impl Default for PageInput {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}
impl PageInput {
    fn resolve(self, models: bool) -> Result<StatisticsOperationsPage, AdminStatisticsError> {
        if !(1..=100).contains(&self.limit)
            || self.offset < 0
            || models && ![20, 50, 100].contains(&self.limit)
        {
            return Err(AdminStatisticsError::Invalid("models require 20/50/100 rows; options require 1..100 rows; offset must be nonnegative".into()));
        }
        Ok(StatisticsOperationsPage {
            limit: self.limit,
            offset: self.offset,
        })
    }
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelOrder {
    Requests,
    TotalTokens,
    Pricing,
    Cost,
    Wallet,
}
impl From<ModelOrder> for FactRankMetricV24 {
    fn from(value: ModelOrder) -> Self {
        match value {
            ModelOrder::Requests => Self::Requests,
            ModelOrder::TotalTokens => Self::TotalTokens,
            ModelOrder::Pricing => Self::Money(OperationsMoneyMetric::Valuation),
            ModelOrder::Cost => Self::Money(OperationsMoneyMetric::Cost),
            ModelOrder::Wallet => Self::Money(OperationsMoneyMetric::WalletDebit),
        }
    }
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Direction {
    Asc,
    Desc,
}
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum OptionKind {
    User,
    Key,
    Provider,
    Physical,
    Primary,
    Logical,
}
impl From<OptionKind> for StatisticsOperationsOptionKind {
    fn from(value: OptionKind) -> Self {
        match value {
            OptionKind::User => Self::User,
            OptionKind::Key => Self::Key,
            OptionKind::Provider => Self::Provider,
            OptionKind::Physical => Self::Physical,
            OptionKind::Primary => Self::Primary,
            OptionKind::Logical => Self::Logical,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AdminFactsInput {
    pub time: AdminStatisticsTimeSelection,
    pub as_of_ms: Option<i64>,
    pub view: OperationsView,
    #[serde(deserialize_with = "filters")]
    pub filters: OperationsFilters,
    pub expected_definition: Option<AdminStatisticsDefinition>,
    pub grouping: Option<StatisticsGroupingV24>,
    pub order: Option<ModelOrder>,
    pub direction: Option<Direction>,
    pub page: Option<PageInput>,
    pub kind: Option<OptionKind>,
    pub search: Option<String>,
}
impl AdminFactsInput {
    pub fn scope(
        &self,
        block: AdminBlock,
        timezone: StatisticsTimezone,
        now: i64,
    ) -> Result<StatisticsAdminScopeV24, AdminStatisticsError> {
        AdminStatisticsDefinition::validate(self.expected_definition)?;
        if block != AdminBlock::Models
            && (self.grouping.is_some() || self.order.is_some() || self.direction.is_some())
            || !matches!(block, AdminBlock::Models | AdminBlock::Options) && self.page.is_some()
            || block != AdminBlock::Options && (self.kind.is_some() || self.search.is_some())
        {
            return Err(AdminStatisticsError::Invalid(
                "parameters do not belong to this statistics block".into(),
            ));
        }
        let time = AdminTimeInput {
            time: self.time.clone(),
            as_of_ms: self.as_of_ms,
        }
        .resolve(timezone, now)
        .map_err(AdminStatisticsError::Time)?;
        if block == AdminBlock::Previous && time.previous.is_none() {
            return Err(AdminStatisticsError::Invalid(
                "this time selection has no previous period".into(),
            ));
        }
        if block == AdminBlock::Analysis && self.view != OperationsView::Request {
            return Err(AdminStatisticsError::Invalid(
                "analysis requires REQUEST".into(),
            ));
        }
        Ok(StatisticsAdminScopeV24 {
            time,
            view: self.view,
            filters: self.filters,
        })
    }
    pub fn models(
        &self,
        scope: StatisticsAdminScopeV24,
    ) -> Result<StatisticsAdminModelsQueryV24, AdminStatisticsError> {
        Ok(StatisticsAdminModelsQueryV24 {
            scope,
            grouping: self.grouping.unwrap_or(StatisticsGroupingV24::Provider),
            order: self.order.unwrap_or(ModelOrder::Requests).into(),
            descending: !matches!(self.direction, Some(Direction::Asc)),
            page: self.page.unwrap_or_default().resolve(true)?,
        })
    }
    pub fn options(
        &self,
        scope: &StatisticsAdminScopeV24,
    ) -> Result<StatisticsOperationsOptionsQuery, AdminStatisticsError> {
        let kind = self.kind.ok_or_else(|| {
            AdminStatisticsError::Invalid("historical option kind is required".into())
        })?;
        let search = self.search.clone().unwrap_or_default();
        if search.chars().count() > 128 {
            return Err(AdminStatisticsError::Invalid(
                "historical option search exceeds 128 characters".into(),
            ));
        }
        Ok(StatisticsOperationsOptionsQuery {
            range: scope.time.current,
            selection: OperationsSelection {
                view: scope.view,
                filters: scope.filters,
                grouping: OperationsGrouping::Physical,
                money_metric: OperationsMoneyMetric::Valuation,
            },
            kind: kind.into(),
            page: self.page.unwrap_or_default().resolve(false)?,
            search,
        })
    }
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AdminHomeInput {
    pub as_of_ms: Option<i64>,
    pub expected_definition: Option<AdminStatisticsDefinition>,
}
impl AdminHomeInput {
    pub fn anchor(&self, now: i64) -> Result<i64, AdminStatisticsError> {
        AdminStatisticsDefinition::validate(self.expected_definition)?;
        let anchor = self.as_of_ms.unwrap_or(now / 1000 * 1000);
        if anchor < 0 || anchor % 1000 != 0 || anchor > now {
            return Err(AdminStatisticsError::Time(
                AdminStatisticsTimeError::InvalidAnchor,
            ));
        }
        Ok(anchor)
    }
}

fn identity<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    use serde::de::Error;
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Exact {
        Text(String),
        Number(i64),
    }
    Option::<Exact>::deserialize(deserializer)?
        .map(|value| match value {
            Exact::Number(id) if id > 0 => Ok(id),
            Exact::Text(text) => text
                .parse::<i64>()
                .ok()
                .filter(|id| *id > 0 && id.to_string() == text)
                .ok_or_else(|| D::Error::custom("expected a canonical positive identity")),
            _ => Err(D::Error::custom("expected a canonical positive identity")),
        })
        .transpose()
}
fn filters<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<OperationsFilters, D::Error> {
    use serde::de::Error;
    #[derive(Default, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct Wire {
        #[serde(deserialize_with = "identity")]
        user_id: Option<i64>,
        #[serde(deserialize_with = "identity")]
        api_key_id: Option<i64>,
        #[serde(deserialize_with = "identity")]
        physical_model_id: Option<i64>,
        #[serde(deserialize_with = "identity")]
        primary_model_id: Option<i64>,
        #[serde(deserialize_with = "identity")]
        logical_model_id: Option<i64>,
        #[serde(deserialize_with = "identity")]
        provider_id: Option<i64>,
        channel_api: Option<cyder_domain::channel::ChannelApiId>,
        protocol: Option<cyder_domain::enums::DownstreamProtocol>,
        operation: Option<cyder_domain::enums::RequestOperation>,
        status: Option<cyder_domain::enums::RequestRecordStatus>,
        response_mode: Option<cyder_domain::enums::ActualResponseMode>,
        source: Option<OperationsTrafficSource>,
        failure_category: Option<cyder_domain::statistics::quality::QualityFailureCategory>,
    }
    let w = Wire::deserialize(deserializer)?;
    OperationsFilters {
        user_id: w.user_id,
        api_key_id: w.api_key_id,
        physical_model_id: w.physical_model_id,
        primary_model_id: w.primary_model_id,
        logical_model_id: w.logical_model_id,
        provider_id: w.provider_id,
        channel_api: w.channel_api,
        protocol: w.protocol,
        operation: w.operation,
        status: w.status,
        response_mode: w.response_mode,
        source: w.source,
        failure_category: w.failure_category,
    }
    .validate()
    .map_err(D::Error::custom)
}
