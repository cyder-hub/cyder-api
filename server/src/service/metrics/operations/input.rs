use super::OperationsQueryError;
use cyder_database::statistics::{
    STATISTICS_SCHEMA_EPOCH, StatisticsOperationsOptionKind, StatisticsOperationsOptionsQuery,
    StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
};
use cyder_domain::statistics::{
    StatisticsPreset, StatisticsRange, StatisticsTimezone,
    comparison::OperationsComparisonPlan,
    operations::*,
    quality::{QUALITY_HISTOGRAM_VERSION, QUALITY_METRIC_DEFINITION_VERSION},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OperationsDefinition {
    pub statistics_epoch: u16,
    pub quality_version: u16,
    pub histogram_version: u16,
}
impl OperationsDefinition {
    pub const CURRENT: Self = Self {
        statistics_epoch: STATISTICS_SCHEMA_EPOCH as u16,
        quality_version: QUALITY_METRIC_DEFINITION_VERSION,
        histogram_version: QUALITY_HISTOGRAM_VERSION,
    };
    fn validate(expected: Option<Self>) -> Result<(), OperationsQueryError> {
        if expected.is_some_and(|value| value != Self::CURRENT) {
            Err(OperationsQueryError::DefinitionConflict(Self::CURRENT))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct OperationsPageInput {
    pub limit: i64,
    pub offset: i64,
}
impl Default for OperationsPageInput {
    fn default() -> Self {
        Self {
            limit: 50,
            offset: 0,
        }
    }
}
impl OperationsPageInput {
    fn resolve(self) -> Result<StatisticsOperationsPage, OperationsQueryError> {
        if !(1..=100).contains(&self.limit) || self.offset < 0 {
            return Err(OperationsQueryError::Invalid(
                "page requires limit 1..100 and nonnegative offset".into(),
            ));
        }
        Ok(StatisticsOperationsPage {
            limit: self.limit,
            offset: self.offset,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum OperationsOrderInput {
    #[default]
    Requests,
    OutputTokens,
    Money,
}
impl From<OperationsOrderInput> for StatisticsOperationsOrder {
    fn from(value: OperationsOrderInput) -> Self {
        match value {
            OperationsOrderInput::Requests => Self::Requests,
            OperationsOrderInput::OutputTokens => Self::OutputTokens,
            OperationsOrderInput::Money => Self::Money,
        }
    }
}

/// Numeric JSON IDs remain exact in Rust; decimal strings also support browser
/// IDs above 2^53. Unknown fields still pass through the closed domain decoder.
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
        #[serde(alias = "model_id", deserialize_with = "identity")]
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct OperationsUsageInput {
    pub range: Option<StatisticsRange>,
    pub preset: Option<StatisticsPreset>,
    pub view: OperationsView,
    pub grouping: OperationsGrouping,
    pub metric: OperationsMoneyMetric,
    #[serde(deserialize_with = "filters")]
    pub filters: OperationsFilters,
    pub model_page: OperationsPageInput,
    pub order: OperationsOrderInput,
    pub expected_definition: Option<OperationsDefinition>,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedOperations {
    pub timezone: StatisticsTimezone,
    pub snapshot_ms: i64,
    pub query: StatisticsOperationsQuery,
    pub order: OperationsOrderInput,
}
fn invalid(e: impl std::fmt::Display) -> OperationsQueryError {
    OperationsQueryError::Invalid(e.to_string())
}
fn range(
    range: Option<StatisticsRange>,
    preset: Option<StatisticsPreset>,
    timezone: StatisticsTimezone,
    snapshot_ms: i64,
) -> Result<StatisticsRange, OperationsQueryError> {
    match (range, preset) {
        (Some(_), Some(_)) => Err(invalid("choose one absolute range or calendar preset")),
        (Some(r), None) => r.validate(snapshot_ms).map_err(invalid),
        (None, preset) => StatisticsRange::from_preset(
            preset.unwrap_or(StatisticsPreset::Today),
            timezone,
            snapshot_ms.div_euclid(1000) * 1000,
        )
        .map_err(invalid),
    }
}
impl OperationsUsageInput {
    pub fn resolve(
        &self,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<ResolvedOperations, OperationsQueryError> {
        OperationsDefinition::validate(self.expected_definition)?;
        let selection = OperationsSelection {
            view: self.view,
            grouping: self.grouping,
            money_metric: self.metric,
            filters: self.filters,
        }
        .validate()
        .map_err(invalid)?;
        let current = range(self.range, self.preset, timezone, snapshot_ms)?;
        let plan = if self.range.is_some() {
            OperationsComparisonPlan::for_custom(current, timezone, snapshot_ms, selection)
        } else {
            OperationsComparisonPlan::for_preset(
                self.preset.unwrap_or(StatisticsPreset::Today),
                timezone,
                snapshot_ms.div_euclid(1000) * 1000,
                selection,
            )
        }
        .map_err(invalid)?;
        Ok(ResolvedOperations {
            timezone,
            snapshot_ms,
            query: StatisticsOperationsQuery {
                plan,
                page: self.model_page.resolve()?,
                order: self.order.into(),
            },
            order: self.order,
        })
    }
}
pub(crate) fn wire_filters(filters: OperationsFilters) -> serde_json::Value {
    let mut value = serde_json::to_value(filters).expect("closed operations filters serialize");
    for name in [
        "user_id",
        "api_key_id",
        "physical_model_id",
        "primary_model_id",
        "logical_model_id",
        "provider_id",
    ] {
        if let Some(id) = value[name].as_i64() {
            value[name] = serde_json::json!(id.to_string());
        }
    }
    value
}
impl ResolvedOperations {
    pub fn cache_key(&self) -> Result<String, OperationsQueryError> {
        let q = &self.query;
        let selection = q.plan.selection;
        serde_json::to_string(&(
            "operations-page-v1",
            OperationsDefinition::CURRENT,
            self.timezone.name(),
            q.plan.current,
            q.plan.previous,
            selection.view,
            selection.grouping,
            selection.money_metric,
            selection.filters,
            q.plan.granularity,
            q.page.limit,
            q.page.offset,
            self.order,
        ))
        .map_err(invalid)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum OperationsOptionInput {
    #[default]
    Provider,
    #[serde(alias = "MODEL")]
    Physical,
    Primary,
    Logical,
    User,
    #[serde(alias = "KEY")]
    ApiKey,
}
impl From<OperationsOptionInput> for StatisticsOperationsOptionKind {
    fn from(value: OperationsOptionInput) -> Self {
        match value {
            OperationsOptionInput::Provider => Self::Provider,
            OperationsOptionInput::Physical => Self::Physical,
            OperationsOptionInput::Primary => Self::Primary,
            OperationsOptionInput::Logical => Self::Logical,
            OperationsOptionInput::User => Self::User,
            OperationsOptionInput::ApiKey => Self::Key,
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct OperationsOptionsInput {
    pub range: Option<StatisticsRange>,
    pub preset: Option<StatisticsPreset>,
    pub view: OperationsView,
    pub grouping: OperationsGrouping,
    pub metric: OperationsMoneyMetric,
    #[serde(deserialize_with = "filters")]
    pub filters: OperationsFilters,
    pub kind: OperationsOptionInput,
    pub page: OperationsPageInput,
    pub search: String,
    pub expected_definition: Option<OperationsDefinition>,
}
impl OperationsOptionsInput {
    pub fn resolve(
        &self,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<StatisticsOperationsOptionsQuery, OperationsQueryError> {
        OperationsDefinition::validate(self.expected_definition)?;
        if self.search.chars().count() > 128 {
            return Err(invalid("search is limited to 128 characters"));
        }
        let selection = OperationsSelection {
            view: self.view,
            grouping: self.grouping,
            money_metric: self.metric,
            filters: self.filters,
        }
        .validate()
        .map_err(invalid)?;
        Ok(StatisticsOperationsOptionsQuery {
            range: range(self.range, self.preset, timezone, snapshot_ms)?,
            selection,
            kind: self.kind.into(),
            page: self.page.resolve()?,
            search: self.search.clone(),
        })
    }
    pub fn cache_key(
        &self,
        timezone: StatisticsTimezone,
        range: StatisticsRange,
    ) -> Result<String, OperationsQueryError> {
        serde_json::to_string(&(
            "operations-options-v1",
            OperationsDefinition::CURRENT,
            timezone.name(),
            range,
            self.view,
            self.grouping,
            self.metric,
            self.filters,
            self.kind,
            self.page,
            self.search.as_str(),
        ))
        .map_err(invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn resolve(value: serde_json::Value) -> Result<ResolvedOperations, OperationsQueryError> {
        serde_json::from_value::<OperationsUsageInput>(value)
            .unwrap()
            .resolve(
                StatisticsTimezone::parse("America/New_York").unwrap(),
                1_800_000_000_123,
            )
    }
    #[test]
    fn explicit_view_definition_and_common_period_limits_are_validated_before_cache() {
        assert!(resolve(json!({"view":"COMPONENT","metric":"WALLET_DEBIT"})).is_err());
        assert!(matches!(
            resolve(
                json!({"expected_definition":{"statistics_epoch":2,"quality_version":1,"histogram_version":1}})
            ),
            Err(OperationsQueryError::DefinitionConflict(_))
        ));
        assert!(resolve(json!({"model_page":{"limit":101}})).is_err());
        assert!(resolve(json!({"range":{"start_ms":1,"end_ms":2},"preset":"TODAY"})).is_err());
        let plan = resolve(json!({"preset":"LAST_THIRTY_DAYS"}))
            .unwrap()
            .query
            .plan;
        assert!(plan.current_buckets.len() + plan.previous_buckets.len() <= 1000);
        assert!(plan.previous.unwrap().end_ms <= plan.current.start_ms);
    }
    #[test]
    fn historical_ids_remain_exact_and_filters_are_closed() {
        let plan=resolve(json!({"filters":{"api_key_id":"9223372036854775807","model_id":"9007199254740993","provider_id":"4"}})).unwrap();
        assert_eq!(plan.query.plan.selection.filters.api_key_id, Some(i64::MAX));
        assert_eq!(
            wire_filters(plan.query.plan.selection.filters)["physical_model_id"],
            "9007199254740993"
        );
        for fields in [
            json!({"api_key_id":"01"}),
            json!({"api_key_id":"9223372036854775808"}),
            json!({"model_id":1,"physical_model_id":2}),
            json!({"credential":true}),
            json!({"user_id":0}),
        ] {
            assert!(
                serde_json::from_value::<OperationsUsageInput>(json!({"filters":fields})).is_err()
            );
        }
        for raw in [
            r#"{"filters":{"api_key_id":"1","api_key_id":"2"}}"#,
            r#"{"filters":{"model_id":"1","physical_model_id":"2"}}"#,
            r#"{"filters":{"api_key_id":1.0}}"#,
        ] {
            assert!(
                serde_json::from_str::<OperationsUsageInput>(raw).is_err(),
                "{raw}"
            );
            assert!(
                serde_json::from_str::<OperationsOptionsInput>(raw).is_err(),
                "{raw}"
            );
        }
    }
    #[test]
    fn cache_identity_includes_every_read_dimension_and_both_periods() {
        let base = resolve(json!({"preset":"LAST_THIRTY_DAYS"})).unwrap();
        let base_key = base.cache_key().unwrap();
        for changed in [
            json!({"preset":"LAST_THIRTY_DAYS","view":"COMPONENT"}),
            json!({"preset":"LAST_THIRTY_DAYS","grouping":"LOGICAL"}),
            json!({"preset":"LAST_THIRTY_DAYS","metric":"COST"}),
            json!({"preset":"LAST_THIRTY_DAYS","filters":{"api_key_id":7}}),
            json!({"preset":"LAST_THIRTY_DAYS","model_page":{"offset":50}}),
            json!({"preset":"LAST_THIRTY_DAYS","order":"OUTPUT_TOKENS"}),
        ] {
            assert_ne!(resolve(changed).unwrap().cache_key().unwrap(), base_key);
        }
        let mut prior = base.clone();
        prior.query.plan.previous.as_mut().unwrap().start_ms -= 1;
        assert_ne!(prior.cache_key().unwrap(), base_key);
    }
}
