use std::collections::BTreeMap;

use cyder_domain::{
    cost::{rate_card::CurrencyCode, rating::RatingStatus},
    usage::{UsageDetail, UsageMeter},
};

use super::{
    CostAnalysisError, CostAnalysisInterval, CostAnalysisPeriodMoney,
    CostAnalysisPeriodSummaryRequest, CostAnalysisPeriodSummaryResponse, CostAnalysisPeriodTop5,
    CostAnalysisPeriodTopRow, CostAnalysisPeriodTopValue, CostAnalysisPeriodTotals,
    CostAnalysisPeriodTrendPoint, CostAnalysisTimezone, NormalizedCostAnalysisScope,
    ProjectionFreshness, UsageAggregateValue, UsageDetailAggregate, UsageMeterAggregate,
    query::CostAnalysisKernelRow, retrieval::decode_kernel_row, service::CostAnalysisService,
    time::plan_cost_analysis_buckets,
};

use super::money::CheckedPicoAccumulator;
use super::retrieval::normalize_scope;
use super::time::CostAnalysisBucket;

#[derive(Clone, Copy, Debug, Default)]
struct CountAccumulator {
    total: u64,
    known_request_count: u64,
}

impl CountAccumulator {
    fn add_row(&mut self, row: &CostAnalysisKernelRow) -> Result<bool, CostAnalysisError> {
        let mut row_total = 0_u64;
        let mut known = false;
        for meter in UsageMeter::TOKEN_METERS {
            if let Some(quantity) = row
                .usage_meters
                .iter()
                .find(|value| value.meter == meter)
                .and_then(|value| value.quantity)
            {
                if quantity < 0 {
                    return Err(CostAnalysisError::ProjectionIntegrity);
                }
                row_total = row_total
                    .checked_add(
                        u64::try_from(quantity).map_err(|_| CostAnalysisError::AmountOutOfRange)?,
                    )
                    .ok_or(CostAnalysisError::AmountOutOfRange)?;
                known = true;
            }
        }
        if known {
            self.total = self
                .total
                .checked_add(row_total)
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
            self.known_request_count = self
                .known_request_count
                .checked_add(1)
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
        }
        Ok(known)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct UsageAccumulator {
    known_sum: i128,
    known_value_count: u64,
    applicable_value_count: u64,
}

impl UsageAccumulator {
    fn add(&mut self, quantity: Option<i64>) -> Result<(), CostAnalysisError> {
        self.applicable_value_count = self
            .applicable_value_count
            .checked_add(1)
            .ok_or(CostAnalysisError::AmountOutOfRange)?;
        if let Some(quantity) = quantity {
            if quantity < 0 {
                return Err(CostAnalysisError::ProjectionIntegrity);
            }
            self.known_sum = self
                .known_sum
                .checked_add(i128::from(quantity))
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
            self.known_value_count = self
                .known_value_count
                .checked_add(1)
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<UsageAggregateValue, CostAnalysisError> {
        Ok(UsageAggregateValue {
            known_sum: (self.known_value_count > 0)
                .then(|| i64::try_from(self.known_sum))
                .transpose()
                .map_err(|_| CostAnalysisError::AmountOutOfRange)?,
            known_value_count: self.known_value_count,
            applicable_value_count: self.applicable_value_count,
        })
    }
}

#[derive(Clone, Debug, Default)]
struct MoneyAccumulator {
    amount: CheckedPicoAccumulator,
    request_count: u64,
}

impl MoneyAccumulator {
    fn add(&mut self, amount: i64) -> Result<(), CostAnalysisError> {
        if amount < 0 {
            return Err(CostAnalysisError::ProjectionIntegrity);
        }
        self.amount
            .add(amount)
            .map_err(|_| CostAnalysisError::AmountOutOfRange)?;
        self.request_count = self
            .request_count
            .checked_add(1)
            .ok_or(CostAnalysisError::AmountOutOfRange)?;
        Ok(())
    }

    fn output(self, currency_code: CurrencyCode) -> CostAnalysisPeriodMoney {
        CostAnalysisPeriodMoney {
            currency_code,
            amount_picos: self.amount.total_picos().to_string(),
            request_count: self.request_count,
        }
    }
}

#[derive(Clone, Debug)]
struct BucketAccumulator {
    bucket: CostAnalysisBucket,
    request_count: u64,
    tokens: CountAccumulator,
    original_costs: BTreeMap<CurrencyCode, MoneyAccumulator>,
}

#[derive(Clone, Debug)]
struct TopAccumulator {
    provider_id: i64,
    provider_name: String,
    model_id: i64,
    model_name: String,
    latest_event_key: (i64, i64),
    request_count: u64,
    usd: MoneyAccumulator,
    original_costs: BTreeMap<CurrencyCode, MoneyAccumulator>,
    tokens: CountAccumulator,
}

impl TopAccumulator {
    fn new(row: &CostAnalysisKernelRow) -> Result<Self, CostAnalysisError> {
        let provider = row
            .provider
            .as_ref()
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        let model = row
            .model
            .as_ref()
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        Ok(Self {
            provider_id: provider.id,
            provider_name: provider.snapshot_label.clone(),
            model_id: model.id,
            model_name: model.snapshot_label.clone(),
            latest_event_key: (row.cost_event_at, row.request_record_id),
            request_count: 0,
            usd: MoneyAccumulator::default(),
            original_costs: BTreeMap::new(),
            tokens: CountAccumulator::default(),
        })
    }

    fn refresh_identity(&mut self, row: &CostAnalysisKernelRow) {
        let event_key = (row.cost_event_at, row.request_record_id);
        if event_key > self.latest_event_key {
            if let (Some(provider), Some(model)) = (row.provider.as_ref(), row.model.as_ref()) {
                self.latest_event_key = event_key;
                self.provider_name = provider.snapshot_label.clone();
                self.model_name = model.snapshot_label.clone();
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PeriodSummaryAccumulator {
    scope: NormalizedCostAnalysisScope,
    interval: CostAnalysisInterval,
    request_count: u64,
    tokens: CountAccumulator,
    original_costs: BTreeMap<CurrencyCode, MoneyAccumulator>,
    usage_meters: [UsageAccumulator; 7],
    usage_details: [UsageAccumulator; 3],
    buckets: Vec<BucketAccumulator>,
    top: BTreeMap<(i64, i64), TopAccumulator>,
}

impl PeriodSummaryAccumulator {
    pub(crate) fn new(
        scope: NormalizedCostAnalysisScope,
        timezone: CostAnalysisTimezone,
        interval: CostAnalysisInterval,
    ) -> Result<Self, CostAnalysisError> {
        if !matches!(
            interval,
            CostAnalysisInterval::Hour | CostAnalysisInterval::Day
        ) {
            return Err(CostAnalysisError::InvalidRequest(
                "period summary interval must be HOUR or DAY".into(),
            ));
        }
        let (_, planned_buckets) = plan_cost_analysis_buckets(scope.range, timezone, interval)?;
        let buckets = planned_buckets
            .into_iter()
            .map(|bucket| BucketAccumulator {
                bucket,
                request_count: 0,
                tokens: CountAccumulator::default(),
                original_costs: BTreeMap::new(),
            })
            .collect();
        Ok(Self {
            scope,
            interval,
            request_count: 0,
            tokens: CountAccumulator::default(),
            original_costs: BTreeMap::new(),
            usage_meters: [UsageAccumulator::default(); 7],
            usage_details: [UsageAccumulator::default(); 3],
            buckets,
            top: BTreeMap::new(),
        })
    }

    pub(crate) fn fold(&mut self, row: &CostAnalysisKernelRow) -> Result<(), CostAnalysisError> {
        if row.cost_event_at < self.scope.range.start_time
            || row.cost_event_at >= self.scope.range.end_time
        {
            return Err(CostAnalysisError::ProjectionIntegrity);
        }
        self.request_count = self
            .request_count
            .checked_add(1)
            .ok_or(CostAnalysisError::AmountOutOfRange)?;
        self.tokens.add_row(row)?;
        for value in &row.usage_meters {
            self.usage_meters[value.meter.index()].add(value.quantity)?;
        }
        for value in &row.usage_details {
            self.usage_details[value.detail.index()].add(value.quantity)?;
        }

        let bucket_index = self
            .buckets
            .partition_point(|bucket| bucket.bucket.bucket_end_ms <= row.cost_event_at);
        let bucket = self
            .buckets
            .get_mut(bucket_index)
            .filter(|bucket| bucket.bucket.bucket_start_ms <= row.cost_event_at)
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        bucket.request_count = bucket
            .request_count
            .checked_add(1)
            .ok_or(CostAnalysisError::AmountOutOfRange)?;
        bucket.tokens.add_row(row)?;

        let local_amount = local_known_amount(row)?;
        if let Some((currency, amount)) = &local_amount {
            self.original_costs
                .entry(currency.clone())
                .or_default()
                .add(*amount)?;
            bucket
                .original_costs
                .entry(currency.clone())
                .or_default()
                .add(*amount)?;
        }

        if let (Some(provider), Some(model)) = (row.provider.as_ref(), row.model.as_ref()) {
            let key = (provider.id, model.id);
            let top = self.top.entry(key).or_insert(TopAccumulator::new(row)?);
            top.refresh_identity(row);
            top.request_count = top
                .request_count
                .checked_add(1)
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
            if let Some(amount) = row.usd_amount_picos {
                top.usd.add(amount)?;
            }
            if let Some((currency, amount)) = local_amount {
                top.original_costs
                    .entry(currency)
                    .or_default()
                    .add(amount)?;
            }
            top.tokens.add_row(row)?;
        }
        Ok(())
    }

    pub(crate) fn finish(
        self,
        scan_count: u64,
        freshness: ProjectionFreshness,
    ) -> Result<CostAnalysisPeriodSummaryResponse, CostAnalysisError> {
        let totals = CostAnalysisPeriodTotals {
            request_count: self.request_count,
            token_count: (self.tokens.known_request_count > 0).then_some(self.tokens.total),
            token_known_request_count: self.tokens.known_request_count,
            original_costs: finish_money(self.original_costs),
            usage_meters: finish_usage_meters(self.usage_meters)?,
            usage_details: finish_usage_details(self.usage_details)?,
        };
        let trend = self
            .buckets
            .into_iter()
            .map(|bucket| CostAnalysisPeriodTrendPoint {
                bucket: bucket.bucket,
                request_count: bucket.request_count,
                token_count: (bucket.tokens.known_request_count > 0).then_some(bucket.tokens.total),
                token_known_request_count: bucket.tokens.known_request_count,
                original_costs: finish_money(bucket.original_costs),
            })
            .collect();
        let top = CostAnalysisPeriodTop5 {
            cost: finish_cost_top(&self.top)?,
            requests: finish_request_top(&self.top),
            tokens: finish_token_top(&self.top),
        };
        Ok(CostAnalysisPeriodSummaryResponse {
            scope: self.scope,
            interval: self.interval,
            scan_count,
            freshness,
            totals,
            trend,
            top,
        })
    }
}

impl CostAnalysisService {
    pub(crate) async fn period_summary(
        &self,
        request: CostAnalysisPeriodSummaryRequest,
        server_timezone: CostAnalysisTimezone,
    ) -> Result<CostAnalysisPeriodSummaryResponse, CostAnalysisError> {
        if request.scope.filters.model_id.is_some()
            || request.scope.filters.source_id.is_some()
            || request.scope.filters.logical_model_id.is_some()
            || request.scope.filters.requested_model_namespace.is_some()
            || request.scope.filters.requested_model_variant.is_some()
            || request.scope.filters.downstream_protocol.is_some()
            || request.scope.filters.upstream_protocol.is_some()
            || request.scope.filters.model_kind.is_some()
            || request.scope.filters.request_status.is_some()
            || request.scope.filters.usage_completeness.is_some()
            || request.scope.filters.usage_finality.is_some()
            || request.scope.filters.rating_status.is_some()
            || request.scope.filters.currency_code.is_some()
        {
            return Err(CostAnalysisError::InvalidRequest(
                "period summary only supports provider_id and api_key_id filters".into(),
            ));
        }
        let (scope, timezone) = normalize_scope(request.scope, server_timezone)?;
        let accumulator = PeriodSummaryAccumulator::new(scope, timezone, request.interval)?;
        let scope = accumulator.scope.clone();
        let (scan_count, freshness, accumulator) = self
            .fold_projection_snapshot(&scope, accumulator, |accumulator, stored, record| {
                accumulator.fold(&decode_kernel_row(&stored, record)?)?;
                Ok(())
            })
            .await?;
        accumulator.finish(scan_count, freshness)
    }
}

fn local_known_amount(
    row: &CostAnalysisKernelRow,
) -> Result<Option<(CurrencyCode, i64)>, CostAnalysisError> {
    let Some(currency) = row.local_currency_code.clone() else {
        return Ok(None);
    };
    let amount = match row.rating_status {
        Some(RatingStatus::Rated) => row
            .calculated_amount_picos
            .ok_or(CostAnalysisError::ProjectionIntegrity)?,
        Some(RatingStatus::PartiallyRated | RatingStatus::RatingFailed) => {
            let Some(amount) = row.known_subtotal_amount_picos else {
                return Ok(None);
            };
            amount
        }
        Some(RatingStatus::Unrated | RatingStatus::NotBillable) | None => return Ok(None),
    };
    Ok(Some((currency, amount)))
}

fn finish_money(values: BTreeMap<CurrencyCode, MoneyAccumulator>) -> Vec<CostAnalysisPeriodMoney> {
    values
        .into_iter()
        .map(|(currency, value)| value.output(currency))
        .collect()
}

fn finish_usage_meters(
    values: [UsageAccumulator; 7],
) -> Result<Vec<UsageMeterAggregate>, CostAnalysisError> {
    UsageMeter::ALL
        .into_iter()
        .zip(values)
        .map(|(meter, value)| {
            Ok(UsageMeterAggregate {
                meter,
                value: value.finish()?,
            })
        })
        .collect()
}

fn finish_usage_details(
    values: [UsageAccumulator; 3],
) -> Result<Vec<UsageDetailAggregate>, CostAnalysisError> {
    UsageDetail::ALL
        .into_iter()
        .zip(values)
        .map(|(detail, value)| {
            Ok(UsageDetailAggregate {
                detail,
                value: value.finish()?,
            })
        })
        .collect()
}

fn top_row(top: &TopAccumulator, value: CostAnalysisPeriodTopValue) -> CostAnalysisPeriodTopRow {
    CostAnalysisPeriodTopRow {
        provider_id: top.provider_id,
        provider_name: top.provider_name.clone(),
        model_id: top.model_id,
        model_name: top.model_name.clone(),
        value,
    }
}

fn finish_cost_top(
    values: &BTreeMap<(i64, i64), TopAccumulator>,
) -> Result<Vec<CostAnalysisPeriodTopRow>, CostAnalysisError> {
    let mut rows = values
        .values()
        .filter(|value| value.usd.request_count > 0)
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right
            .usd
            .amount
            .total_picos()
            .cmp(&left.usd.amount.total_picos())
            .then_with(|| {
                (left.provider_id, left.model_id).cmp(&(right.provider_id, right.model_id))
            })
    });
    rows.truncate(5);
    Ok(rows
        .into_iter()
        .map(|value| {
            top_row(
                value,
                CostAnalysisPeriodTopValue::Cost {
                    original_costs: finish_money(value.original_costs.clone()),
                },
            )
        })
        .collect())
}

fn finish_request_top(
    values: &BTreeMap<(i64, i64), TopAccumulator>,
) -> Vec<CostAnalysisPeriodTopRow> {
    let mut rows = values.values().collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right.request_count.cmp(&left.request_count).then_with(|| {
            (left.provider_id, left.model_id).cmp(&(right.provider_id, right.model_id))
        })
    });
    rows.truncate(5);
    rows.into_iter()
        .map(|value| {
            top_row(
                value,
                CostAnalysisPeriodTopValue::Requests {
                    request_count: value.request_count,
                },
            )
        })
        .collect()
}

fn finish_token_top(
    values: &BTreeMap<(i64, i64), TopAccumulator>,
) -> Vec<CostAnalysisPeriodTopRow> {
    let mut rows = values
        .values()
        .filter(|value| value.tokens.known_request_count > 0)
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right.tokens.total.cmp(&left.tokens.total).then_with(|| {
            (left.provider_id, left.model_id).cmp(&(right.provider_id, right.model_id))
        })
    });
    rows.truncate(5);
    rows.into_iter()
        .map(|value| {
            top_row(
                value,
                CostAnalysisPeriodTopValue::Tokens {
                    token_count: value.tokens.total,
                    request_count: value.tokens.known_request_count,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        cost::rate_card::CurrencyCode, logical_model::RequestedModelNamespace,
        usage::UsageBillability,
    };

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn dimension(id: i64, label: &str) -> super::super::query::CostAnalysisDimensionValue {
        super::super::query::CostAnalysisDimensionValue {
            id,
            snapshot_label: label.into(),
            event_key: (0, id),
        }
    }

    fn row(
        id: i64,
        event: i64,
        provider_id: i64,
        model_id: i64,
        local_currency: &str,
        local_amount: i64,
        usd_amount: Option<i64>,
        tokens: &[UsageMeter],
    ) -> CostAnalysisKernelRow {
        CostAnalysisKernelRow {
            request_record_id: id,
            cost_event_at: event,
            upstream_dispatched: true,
            api_key: dimension(100 + id, "Key"),
            provider: Some(dimension(provider_id, &format!("Provider {provider_id}"))),
            model: Some(dimension(model_id, &format!("Model {model_id}"))),
            source: None,
            requested_model_namespace: RequestedModelNamespace::Direct,
            logical_model_id: None,
            logical_model_public_name: None,
            usage_billability: Some(UsageBillability::Billable),
            rating_status: Some(RatingStatus::Rated),
            local_currency_code: Some(currency(local_currency)),
            calculated_amount_picos: Some(local_amount),
            known_subtotal_amount_picos: None,
            usage_meters: tokens
                .iter()
                .copied()
                .map(|meter| super::super::query::CostAnalysisKernelUsageMeter {
                    meter,
                    quantity: Some(if meter == UsageMeter::TokenCacheWrite {
                        3
                    } else {
                        7
                    }),
                })
                .collect(),
            usage_details: vec![super::super::query::CostAnalysisKernelUsageDetail {
                detail: UsageDetail::ReasoningOutputTokens,
                quantity: Some(99),
            }],
            reported_profile: cyder_domain::enums::ReportedCostProfile::None,
            reported_state: cyder_domain::cost::rating::ReportedCostState::Absent,
            reported_currency_code: None,
            reported_amount_picos: None,
            usd_coverage: usd_amount.map(|_| cyder_domain::cost::UsdCostCoverage::Complete),
            usd_amount_picos: usd_amount,
            gaps: Vec::new(),
        }
    }

    fn scope(start: i64, end: i64) -> NormalizedCostAnalysisScope {
        NormalizedCostAnalysisScope {
            range: cyder_domain::cost::analysis::CostAnalysisTimeRange::try_new(start, end)
                .unwrap(),
            effective_timezone: "UTC".into(),
            filters: Default::default(),
            currency_scope: super::super::CostAnalysisCurrencyScope::OverallCoverage,
        }
    }

    #[test]
    fn period_cost_top_ranks_by_usd_and_returns_only_original_money() {
        let start = 1_700_000_000_000;
        let day = 86_400_000;
        let mut accumulator = PeriodSummaryAccumulator::new(
            scope(start, start + day * 3),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Day,
        )
        .unwrap();
        accumulator
            .fold(&row(
                1,
                start + 1_000,
                1,
                1,
                "CNY",
                40,
                Some(10),
                &[UsageMeter::TokenUncachedInput],
            ))
            .unwrap();
        accumulator
            .fold(&row(
                2,
                start + day + 1_000,
                1,
                1,
                "CNY",
                40,
                Some(10),
                &[UsageMeter::TokenCacheWrite],
            ))
            .unwrap();
        accumulator
            .fold(&row(
                3,
                start + day * 2 + 1_000,
                2,
                2,
                "USD",
                1,
                None,
                &[UsageMeter::TokenOutput],
            ))
            .unwrap();
        accumulator
            .fold(&row(
                4,
                start + day * 2 + 2_000,
                3,
                3,
                "EUR",
                2,
                Some(30),
                &[UsageMeter::TokenOutput],
            ))
            .unwrap();
        let response = accumulator
            .finish(
                4,
                ProjectionFreshness {
                    source_watermark_at: None,
                    projected_watermark_at: None,
                    freshness_lag_ms: 0,
                    generated_at: start,
                },
            )
            .unwrap();

        assert_eq!(response.totals.request_count, 4);
        assert_eq!(
            response.totals.original_costs[0].currency_code,
            currency("CNY")
        );
        assert_eq!(response.totals.original_costs[0].amount_picos, "80");
        assert_eq!(response.totals.token_count, Some(24));
        assert_eq!(response.trend.len(), 4);
        assert_eq!(response.top.cost.len(), 2);
        assert_eq!(response.top.cost[0].model_id, 3);
        assert_eq!(response.top.cost[1].model_id, 1);
        assert_eq!(
            response.top.cost[0].value,
            CostAnalysisPeriodTopValue::Cost {
                original_costs: vec![CostAnalysisPeriodMoney {
                    currency_code: currency("EUR"),
                    amount_picos: "2".into(),
                    request_count: 1,
                }],
            }
        );
        assert_eq!(response.top.requests[0].model_id, 1);
        assert_eq!(response.top.tokens[0].model_id, 1);
        let wire = serde_json::to_string(&response).unwrap();
        assert!(!wire.contains("usd_amount_picos"));
        assert!(!wire.contains("USD_COST"));
        assert!(wire.contains(r#""metric":"COST""#));
    }

    #[test]
    fn period_rejects_minute_interval_and_bucket_overflow() {
        let start = 1_700_000_000_000;
        let scope = scope(start, start + 60_000);
        assert!(matches!(
            PeriodSummaryAccumulator::new(
                scope,
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Minute,
            ),
            Err(CostAnalysisError::InvalidRequest(_))
        ));
        let range = cyder_domain::cost::analysis::CostAnalysisTimeRange::try_new(
            start,
            start + cyder_domain::cost::analysis::MAX_ANALYSIS_RANGE_MS,
        )
        .unwrap();
        let scope = NormalizedCostAnalysisScope {
            range,
            effective_timezone: "UTC".into(),
            filters: Default::default(),
            currency_scope: super::super::CostAnalysisCurrencyScope::OverallCoverage,
        };
        assert!(matches!(
            PeriodSummaryAccumulator::new(
                scope,
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Hour,
            ),
            Err(CostAnalysisError::QueryScopeTooLarge)
        ));
    }
}
