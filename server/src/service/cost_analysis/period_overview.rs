use std::collections::BTreeMap;

use cyder_database::query_v2::{
    DashboardPeriodTopCostV2, DashboardPeriodTopCountV2, DashboardPeriodUsageFactsV2,
    DashboardPeriodUsageMinuteV2, QueryV2Repository,
};
use cyder_domain::cost::analysis::CostAnalysisTimeRange;
use serde::{Deserialize, Serialize};

use super::time::plan_cost_analysis_buckets;
use super::{
    CostAnalysisBucket, CostAnalysisError, CostAnalysisInterval, CostAnalysisService,
    CostAnalysisTimezone,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DashboardPeriodInterval {
    Hour,
    Day,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashboardPeriodOverviewRequest {
    pub start_time: i64,
    pub end_time: i64,
    pub timezone: String,
    pub interval: DashboardPeriodInterval,
    pub provider_id: Option<i64>,
    pub api_key_id: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DashboardKnownUsage {
    pub known_sum: i64,
    pub known_count: i64,
    pub unknown_count: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DashboardUsageEvidence {
    pub token_uncached_input: DashboardKnownUsage,
    pub token_cache_write: DashboardKnownUsage,
    pub token_cache_read: DashboardKnownUsage,
    pub token_output: DashboardKnownUsage,
    pub request_count: DashboardKnownUsage,
    pub image_input_count: DashboardKnownUsage,
    pub image_output_count: DashboardKnownUsage,
    pub reasoning_output_tokens: DashboardKnownUsage,
    pub image_input_tokens: DashboardKnownUsage,
    pub image_output_tokens: DashboardKnownUsage,
    pub usage_fact_count: i64,
    pub usage_complete_count: i64,
    pub usage_partial_count: i64,
    pub usage_non_final_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodMoney {
    pub currency_code: String,
    pub amount_picos: String,
    pub request_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodTrendPoint {
    pub bucket: CostAnalysisBucket,
    pub success_count: i64,
    pub error_count: i64,
    pub cancelled_count: i64,
    pub token_uncached_input: i64,
    pub token_cache_write: i64,
    pub token_cache_read: i64,
    pub token_output: i64,
    pub original_costs: Vec<DashboardPeriodMoney>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "metric", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DashboardPeriodTopValue {
    Cost {
        original_costs: Vec<DashboardPeriodMoney>,
    },
    Requests {
        request_count: i64,
    },
    Tokens {
        token_count: i64,
        request_count: i64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodTopRow {
    pub provider_id: i64,
    pub provider_name: String,
    pub model_id: i64,
    pub model_name: String,
    pub value: DashboardPeriodTopValue,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodTop5 {
    pub cost: Vec<DashboardPeriodTopRow>,
    pub requests: Vec<DashboardPeriodTopRow>,
    pub tokens: Vec<DashboardPeriodTopRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodTotals {
    pub request_count: i64,
    pub original_costs: Vec<DashboardPeriodMoney>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DashboardPeriodOverviewResponse {
    pub interval: DashboardPeriodInterval,
    pub totals: DashboardPeriodTotals,
    pub trend: Vec<DashboardPeriodTrendPoint>,
    pub top: DashboardPeriodTop5,
    pub usage_evidence: DashboardUsageEvidence,
}

#[derive(Clone, Debug, Default)]
struct MoneyAccumulator {
    amount_picos: i64,
    request_count: i64,
}

#[derive(Clone, Debug, Default)]
struct TrendAccumulator {
    success_count: i64,
    error_count: i64,
    cancelled_count: i64,
    token_uncached_input: i64,
    token_cache_write: i64,
    token_cache_read: i64,
    token_output: i64,
    costs: BTreeMap<String, MoneyAccumulator>,
}

#[derive(Clone, Debug)]
struct TopCostAccumulator {
    provider_name: String,
    model_name: String,
    costs: BTreeMap<String, MoneyAccumulator>,
    usd_amount_picos: Option<i64>,
}

fn checked_add(target: &mut i64, value: i64) -> Result<(), CostAnalysisError> {
    *target = target
        .checked_add(value)
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    Ok(())
}

fn bucket_index(buckets: &[CostAnalysisBucket], timestamp_ms: i64) -> Option<usize> {
    let index = buckets.partition_point(|bucket| bucket.bucket_end_ms <= timestamp_ms);
    buckets.get(index).and_then(|bucket| {
        (timestamp_ms >= bucket.bucket_start_ms && timestamp_ms < bucket.bucket_end_ms)
            .then_some(index)
    })
}

fn add_usage(
    target: &mut DashboardKnownUsage,
    row: &DashboardPeriodUsageMinuteV2,
) -> Result<(), CostAnalysisError> {
    checked_add(&mut target.known_sum, row.known_quantity_sum)?;
    checked_add(&mut target.known_count, row.known_count)?;
    checked_add(&mut target.unknown_count, row.unknown_count)
}

fn is_chargeable(row: &DashboardPeriodUsageMinuteV2) -> bool {
    matches!(row.accounting_role.as_str(), "CHARGEABLE" | "BILLABLE_LEAF")
}

fn accumulate_usage(
    evidence: &mut DashboardUsageEvidence,
    trend: &mut TrendAccumulator,
    row: &DashboardPeriodUsageMinuteV2,
) -> Result<(), CostAnalysisError> {
    let token_input = row.measure == "TOKEN"
        && row.direction == "INPUT"
        && row.purpose == "STANDARD"
        && is_chargeable(row);
    let token_output = row.measure == "TOKEN"
        && row.direction == "OUTPUT"
        && row.purpose == "STANDARD"
        && is_chargeable(row);

    if token_input && row.cache_kind == "UNCACHED" {
        add_usage(&mut evidence.token_uncached_input, row)?;
        checked_add(&mut trend.token_uncached_input, row.known_quantity_sum)?;
    }
    if token_input && row.cache_kind == "WRITE" {
        add_usage(&mut evidence.token_cache_write, row)?;
        checked_add(&mut trend.token_cache_write, row.known_quantity_sum)?;
    }
    if token_input && row.cache_kind == "READ" {
        add_usage(&mut evidence.token_cache_read, row)?;
        checked_add(&mut trend.token_cache_read, row.known_quantity_sum)?;
    }
    if token_output {
        add_usage(&mut evidence.token_output, row)?;
        checked_add(&mut trend.token_output, row.known_quantity_sum)?;
    }
    if row.measure == "IMAGE" && row.direction == "INPUT" {
        add_usage(&mut evidence.image_input_count, row)?;
    }
    if row.measure == "IMAGE" && row.direction == "OUTPUT" {
        add_usage(&mut evidence.image_output_count, row)?;
    }
    if row.measure == "TOKEN" && row.direction == "OUTPUT" && row.purpose == "REASONING" {
        add_usage(&mut evidence.reasoning_output_tokens, row)?;
    }
    if row.measure == "TOKEN" && row.direction == "INPUT" && row.modality == "IMAGE" {
        add_usage(&mut evidence.image_input_tokens, row)?;
    }
    if row.measure == "TOKEN" && row.direction == "OUTPUT" && row.modality == "IMAGE" {
        add_usage(&mut evidence.image_output_tokens, row)?;
    }
    Ok(())
}

fn apply_usage_facts(evidence: &mut DashboardUsageEvidence, facts: DashboardPeriodUsageFactsV2) {
    evidence.usage_fact_count = facts.fact_count;
    evidence.usage_complete_count = facts.complete_count;
    evidence.usage_partial_count = facts.partial_count;
    evidence.usage_non_final_count = facts.non_final_count;
    evidence.request_count = DashboardKnownUsage {
        known_sum: facts.request_count_sum,
        known_count: facts.request_count_known,
        unknown_count: facts.fact_count.saturating_sub(facts.request_count_known),
    };
}

fn money_rows(values: BTreeMap<String, MoneyAccumulator>) -> Vec<DashboardPeriodMoney> {
    values
        .into_iter()
        .map(|(currency_code, value)| DashboardPeriodMoney {
            currency_code,
            amount_picos: value.amount_picos.to_string(),
            request_count: value.request_count,
        })
        .collect()
}

fn top_count_rows(
    mut rows: Vec<DashboardPeriodTopCountV2>,
    metric: fn(i64, i64) -> DashboardPeriodTopValue,
) -> Vec<DashboardPeriodTopRow> {
    rows.sort_by(|left, right| {
        right
            .value
            .cmp(&left.value)
            .then_with(|| left.provider_id.cmp(&right.provider_id))
            .then_with(|| left.model_id.cmp(&right.model_id))
    });
    rows.into_iter()
        .take(5)
        .map(|row| DashboardPeriodTopRow {
            provider_id: row.provider_id,
            provider_name: row.provider_name,
            model_id: row.model_id,
            model_name: row.model_name,
            value: metric(row.value, row.request_count),
        })
        .collect()
}

fn top_cost_rows(
    rows: Vec<DashboardPeriodTopCostV2>,
) -> Result<Vec<DashboardPeriodTopRow>, CostAnalysisError> {
    let mut grouped = BTreeMap::<(i64, i64), TopCostAccumulator>::new();
    for row in rows {
        let entry = grouped
            .entry((row.provider_id, row.model_id))
            .or_insert_with(|| TopCostAccumulator {
                provider_name: row.provider_name.clone(),
                model_name: row.model_name.clone(),
                costs: BTreeMap::new(),
                usd_amount_picos: None,
            });
        let money = entry.costs.entry(row.currency_code).or_default();
        checked_add(&mut money.amount_picos, row.amount_picos)?;
        checked_add(&mut money.request_count, row.request_count)?;
        if let Some(value) = row.usd_amount_picos {
            let total = entry.usd_amount_picos.get_or_insert(0);
            checked_add(total, value)?;
        }
    }
    let mut grouped = grouped
        .into_iter()
        .filter(|(_, value)| value.usd_amount_picos.is_some())
        .collect::<Vec<_>>();
    grouped.sort_by(
        |((left_provider, left_model), left), ((right_provider, right_model), right)| {
            right
                .usd_amount_picos
                .cmp(&left.usd_amount_picos)
                .then_with(|| left_provider.cmp(right_provider))
                .then_with(|| left_model.cmp(right_model))
        },
    );
    Ok(grouped
        .into_iter()
        .take(5)
        .map(|((provider_id, model_id), value)| DashboardPeriodTopRow {
            provider_id,
            provider_name: value.provider_name,
            model_id,
            model_name: value.model_name,
            value: DashboardPeriodTopValue::Cost {
                original_costs: money_rows(value.costs),
            },
        })
        .collect())
}

impl CostAnalysisService {
    pub(crate) async fn dashboard_period_overview(
        &self,
        request: DashboardPeriodOverviewRequest,
    ) -> Result<DashboardPeriodOverviewResponse, CostAnalysisError> {
        if request.provider_id.is_some_and(|value| value <= 0)
            || request.api_key_id.is_some_and(|value| value <= 0)
        {
            return Err(CostAnalysisError::InvalidRequest(
                "filters must be positive identifiers".into(),
            ));
        }
        let range = CostAnalysisTimeRange::try_new(request.start_time, request.end_time)
            .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
        let timezone = CostAnalysisTimezone::parse(&request.timezone)
            .map_err(|error| CostAnalysisError::InvalidRequest(error.to_string()))?;
        let interval = match request.interval {
            DashboardPeriodInterval::Hour => CostAnalysisInterval::Hour,
            DashboardPeriodInterval::Day => CostAnalysisInterval::Day,
        };
        let (_, buckets) = plan_cost_analysis_buckets(range, timezone, interval)?;

        let (requests, usage, costs, usage_facts, top_requests, top_tokens, top_costs) =
            tokio::try_join!(
                QueryV2Repository::dashboard_period_request_minutes(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_usage_minutes(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_cost_minutes(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_usage_facts(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_top_requests(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_top_tokens(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
                QueryV2Repository::dashboard_period_top_costs(
                    &self.database,
                    request.start_time,
                    request.end_time,
                    request.provider_id,
                    request.api_key_id
                ),
            )
            .map_err(|_| CostAnalysisError::Storage)?;

        let mut trend = vec![TrendAccumulator::default(); buckets.len()];
        let mut total_request_count = 0_i64;
        for row in requests {
            let Some(index) = bucket_index(&buckets, row.bucket_start_ms) else {
                continue;
            };
            checked_add(&mut total_request_count, row.request_count)?;
            checked_add(&mut trend[index].success_count, row.success_count)?;
            checked_add(&mut trend[index].error_count, row.error_count)?;
            checked_add(&mut trend[index].cancelled_count, row.cancelled_count)?;
        }

        let mut evidence = DashboardUsageEvidence::default();
        for row in usage {
            let Some(index) = bucket_index(&buckets, row.bucket_start_ms) else {
                continue;
            };
            accumulate_usage(&mut evidence, &mut trend[index], &row)?;
        }
        apply_usage_facts(&mut evidence, usage_facts);

        let mut total_costs = BTreeMap::<String, MoneyAccumulator>::new();
        for row in costs {
            let Some(index) = bucket_index(&buckets, row.bucket_start_ms) else {
                continue;
            };
            let bucket_money = trend[index]
                .costs
                .entry(row.currency_code.clone())
                .or_default();
            checked_add(&mut bucket_money.amount_picos, row.amount_picos)?;
            checked_add(&mut bucket_money.request_count, row.request_count)?;
            let total_money = total_costs.entry(row.currency_code).or_default();
            checked_add(&mut total_money.amount_picos, row.amount_picos)?;
            checked_add(&mut total_money.request_count, row.request_count)?;
        }

        let trend = buckets
            .into_iter()
            .zip(trend)
            .map(|(bucket, point)| DashboardPeriodTrendPoint {
                bucket,
                success_count: point.success_count,
                error_count: point.error_count,
                cancelled_count: point.cancelled_count,
                token_uncached_input: point.token_uncached_input,
                token_cache_write: point.token_cache_write,
                token_cache_read: point.token_cache_read,
                token_output: point.token_output,
                original_costs: money_rows(point.costs),
            })
            .collect();

        Ok(DashboardPeriodOverviewResponse {
            interval: request.interval,
            totals: DashboardPeriodTotals {
                request_count: total_request_count,
                original_costs: money_rows(total_costs),
            },
            trend,
            top: DashboardPeriodTop5 {
                cost: top_cost_rows(top_costs)?,
                requests: top_count_rows(top_requests, |request_count, _| {
                    DashboardPeriodTopValue::Requests { request_count }
                }),
                tokens: top_count_rows(top_tokens, |token_count, request_count| {
                    DashboardPeriodTopValue::Tokens {
                        token_count,
                        request_count,
                    }
                }),
            },
            usage_evidence: evidence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;

    fn usage_row(
        cache_kind: &str,
        known_sum: i64,
        known_count: i64,
        unknown_count: i64,
    ) -> DashboardPeriodUsageMinuteV2 {
        DashboardPeriodUsageMinuteV2 {
            bucket_start_ms: 0,
            measure: "TOKEN".into(),
            direction: "INPUT".into(),
            modality: "TEXT".into(),
            cache_kind: cache_kind.into(),
            purpose: "STANDARD".into(),
            accounting_role: "CHARGEABLE".into(),
            known_quantity_sum: known_sum,
            known_count,
            unknown_count,
        }
    }

    #[tokio::test]
    async fn empty_period_returns_zero_filled_dashboard_instead_of_storage_error() {
        let database =
            TestDatabase::new_sqlite_default("cost-analysis-empty-dashboard-period.sqlite").await;
        let runtime = database.runtime();
        let service = CostAnalysisService::new(
            runtime.clone(),
            crate::config::CostAnalysisConfig::default(),
        );

        let response = service
            .dashboard_period_overview(DashboardPeriodOverviewRequest {
                start_time: 0,
                end_time: 3_600_000,
                timezone: "UTC".into(),
                interval: DashboardPeriodInterval::Hour,
                provider_id: None,
                api_key_id: None,
            })
            .await
            .expect("an empty dashboard period should be a successful zero result");

        assert_eq!(response.totals.request_count, 0);
        assert!(response.totals.original_costs.is_empty());
        assert_eq!(response.usage_evidence, DashboardUsageEvidence::default());
        assert!(response.top.cost.is_empty());
        assert!(response.top.requests.is_empty());
        assert!(response.top.tokens.is_empty());
        assert!(!response.trend.is_empty());
        assert!(response.trend.iter().all(|point| {
            point.success_count == 0
                && point.error_count == 0
                && point.cancelled_count == 0
                && point.token_uncached_input == 0
                && point.token_cache_write == 0
                && point.token_cache_read == 0
                && point.token_output == 0
                && point.original_costs.is_empty()
        }));

        drop(service);
        runtime.close_and_drain().await;
    }

    #[test]
    fn typed_usage_keeps_cache_evidence_and_trend_in_the_same_meter() {
        let mut evidence = DashboardUsageEvidence::default();
        let mut trend = TrendAccumulator::default();
        accumulate_usage(&mut evidence, &mut trend, &usage_row("READ", 40, 1, 2)).unwrap();

        assert_eq!(evidence.token_cache_read.known_sum, 40);
        assert_eq!(evidence.token_cache_read.known_count, 1);
        assert_eq!(evidence.token_cache_read.unknown_count, 2);
        assert_eq!(trend.token_cache_read, 40);
        assert_eq!(evidence.token_uncached_input.known_sum, 0);
    }

    #[test]
    fn request_and_token_rankings_are_descending_and_bounded_to_five() {
        let rows = (1..=7)
            .map(|id| DashboardPeriodTopCountV2 {
                provider_id: id,
                provider_name: format!("provider-{id}"),
                model_id: id,
                model_name: format!("model-{id}"),
                value: id * 10,
                request_count: id,
            })
            .collect();
        let result = top_count_rows(rows, |token_count, request_count| {
            DashboardPeriodTopValue::Tokens {
                token_count,
                request_count,
            }
        });

        assert_eq!(result.len(), 5);
        assert_eq!(result[0].provider_id, 7);
        assert_eq!(result[4].provider_id, 3);
    }

    #[test]
    fn cost_ranking_uses_available_usd_evidence_and_preserves_original_currencies() {
        let rows = vec![
            DashboardPeriodTopCostV2 {
                provider_id: 1,
                provider_name: "provider-1".into(),
                model_id: 10,
                model_name: "model-10".into(),
                currency_code: "USD".into(),
                amount_picos: 100,
                request_count: 1,
                usd_amount_picos: Some(100),
            },
            DashboardPeriodTopCostV2 {
                provider_id: 1,
                provider_name: "provider-1".into(),
                model_id: 10,
                model_name: "model-10".into(),
                currency_code: "EUR".into(),
                amount_picos: 200,
                request_count: 1,
                usd_amount_picos: None,
            },
            DashboardPeriodTopCostV2 {
                provider_id: 2,
                provider_name: "provider-2".into(),
                model_id: 20,
                model_name: "model-20".into(),
                currency_code: "USD".into(),
                amount_picos: 90,
                request_count: 1,
                usd_amount_picos: Some(90),
            },
            DashboardPeriodTopCostV2 {
                provider_id: 3,
                provider_name: "provider-3".into(),
                model_id: 30,
                model_name: "model-30".into(),
                currency_code: "CNY".into(),
                amount_picos: 500,
                request_count: 1,
                usd_amount_picos: None,
            },
        ];

        let result = top_cost_rows(rows).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].provider_id, 1);
        let DashboardPeriodTopValue::Cost { original_costs } = &result[0].value else {
            panic!("expected a cost ranking row");
        };
        assert_eq!(original_costs.len(), 2);
        assert_eq!(result[1].provider_id, 2);
    }
}
