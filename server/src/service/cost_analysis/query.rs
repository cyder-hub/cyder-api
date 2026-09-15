use std::collections::{BTreeMap, BTreeSet};

use {
    cyder_domain::cost::{
        MoneyOutputError, UsdCostCoverage,
        analysis::CostAnalysisLogicalBucket,
        rate_card::CurrencyCode,
        rating::{RatingStatus, ReportedCostState},
    },
    cyder_domain::enums::ReportedCostProfile,
    cyder_domain::logical_model::RequestedModelNamespace,
    cyder_domain::usage::{UsageBillability, UsageDetail, UsageMeter},
};

use super::{
    CostAnalysisError, CostAnalysisGapCode, CostAnalysisInterval, CostAnalysisQueryResponse,
    CostAnalysisTimeRange, CostAnalysisTimezone, CostAnalysisTopDimension,
    CurrencyPartitionSummary, GapDistributionRow, KnownCostContribution, KnownCostContributionKind,
    MAX_QUERY_SCAN_ROWS, NormalizedCostAnalysisScope, ProjectionFreshness, RatingCoverageSummary,
    ReportedComparisonSummary, ReportedCoverageSummary, RequestCoverageSummary,
    UsageAggregateValue, UsageDetailAggregate, UsageMeterAggregate,
    money::{CheckedPicoAccumulator, finalize_relative_difference_ppm},
    time::plan_cost_analysis_buckets,
    types::{CostAnalysisTopRow, CostAnalysisTrendPoint, CostMoneySummary},
    validate_top_n,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisDimensionValue {
    pub(crate) id: i64,
    pub(crate) snapshot_label: String,
    pub(crate) event_key: (i64, i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisKernelUsageMeter {
    pub(crate) meter: UsageMeter,
    pub(crate) quantity: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisKernelUsageDetail {
    pub(crate) detail: UsageDetail,
    pub(crate) quantity: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisKernelGap {
    pub(crate) code: CostAnalysisGapCode,
    pub(crate) meter: Option<UsageMeter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisKernelRow {
    pub(crate) request_record_id: i64,
    pub(crate) cost_event_at: i64,
    pub(crate) upstream_dispatched: bool,
    pub(crate) api_key: CostAnalysisDimensionValue,
    pub(crate) provider: Option<CostAnalysisDimensionValue>,
    pub(crate) model: Option<CostAnalysisDimensionValue>,
    pub(crate) source: Option<CostAnalysisDimensionValue>,
    pub(crate) requested_model_namespace: RequestedModelNamespace,
    pub(crate) logical_model_id: Option<i64>,
    pub(crate) logical_model_public_name: Option<String>,
    pub(crate) usage_billability: Option<UsageBillability>,
    pub(crate) rating_status: Option<RatingStatus>,
    pub(crate) local_currency_code: Option<CurrencyCode>,
    pub(crate) calculated_amount_picos: Option<i64>,
    pub(crate) known_subtotal_amount_picos: Option<i64>,
    pub(crate) usage_meters: Vec<CostAnalysisKernelUsageMeter>,
    pub(crate) usage_details: Vec<CostAnalysisKernelUsageDetail>,
    pub(crate) reported_profile: ReportedCostProfile,
    pub(crate) reported_state: ReportedCostState,
    pub(crate) reported_currency_code: Option<CurrencyCode>,
    pub(crate) reported_amount_picos: Option<i64>,
    pub(crate) usd_coverage: Option<UsdCostCoverage>,
    pub(crate) usd_amount_picos: Option<i64>,
    pub(crate) gaps: Vec<CostAnalysisKernelGap>,
}

#[derive(Clone, Copy, Debug, Default)]
struct UsageAccumulator {
    known_sum: i128,
    known_value_count: u64,
    applicable_value_count: u64,
}

impl UsageAccumulator {
    fn add(&mut self, quantity: Option<i64>) -> Result<(), CostAnalysisError> {
        increment(&mut self.applicable_value_count)?;
        if let Some(quantity) = quantity {
            if quantity < 0 {
                return Err(CostAnalysisError::ProjectionIntegrity);
            }
            self.known_sum = self
                .known_sum
                .checked_add(i128::from(quantity))
                .ok_or(CostAnalysisError::AmountOutOfRange)?;
            increment(&mut self.known_value_count)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<UsageAggregateValue, CostAnalysisError> {
        Ok(UsageAggregateValue {
            known_sum: if self.known_value_count == 0 {
                None
            } else {
                Some(
                    i64::try_from(self.known_sum)
                        .map_err(|_| CostAnalysisError::AmountOutOfRange)?,
                )
            },
            known_value_count: self.known_value_count,
            applicable_value_count: self.applicable_value_count,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct MoneyAccumulator {
    complete: CheckedPicoAccumulator,
    known: CheckedPicoAccumulator,
    rated_count: u64,
    billable_count: u64,
    contribution_amounts: [CheckedPicoAccumulator; 3],
    contribution_counts: [u64; 3],
}

#[derive(Clone, Copy, Debug, Default)]
struct CurrencyAccumulator {
    request_count: u64,
    rated_request_count: u64,
    known: CheckedPicoAccumulator,
}

#[derive(Clone, Copy, Debug, Default)]
struct TopAccumulator {
    request_count: u64,
    rated_request_count: u64,
    known_value_count: u64,
    known: CheckedPicoAccumulator,
}

#[derive(Clone, Debug)]
struct DimensionTopAccumulator {
    latest_event_key: (i64, i64),
    snapshot_label: String,
    totals: TopAccumulator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum LogicalTopKey {
    LogicalModel(i64),
    Direct,
    UnresolvedLogical,
    Unknown,
}

#[derive(Clone, Debug)]
struct LatestLogicalLabel {
    event_key: (i64, i64),
    snapshot_label: String,
}

#[derive(Clone, Copy, Debug, Default)]
struct ComparisonAccumulator {
    comparable_request_count: u64,
    local: CheckedPicoAccumulator,
    reported: CheckedPicoAccumulator,
    absolute_difference: CheckedPicoAccumulator,
}

#[derive(Clone, Debug)]
struct TrendAccumulator {
    bucket: super::CostAnalysisBucket,
    request_count: u64,
    rated_request_count: u64,
    complete: CheckedPicoAccumulator,
    known: CheckedPicoAccumulator,
    usage_meters: [UsageAccumulator; 7],
    usage_details: [UsageAccumulator; 3],
}

#[derive(Clone, Debug)]
pub(crate) struct CostAnalysisAccumulator {
    scope: NormalizedCostAnalysisScope,
    top_n: u16,
    scan_count: u64,
    request_coverage: RequestCoverageSummary,
    rating_coverage: RatingCoverageSummary,
    reported_coverage: ReportedCoverageSummary,
    currencies: BTreeMap<CurrencyCode, CurrencyAccumulator>,
    selected_currency: Option<CurrencyCode>,
    money: MoneyAccumulator,
    usage_meters: [UsageAccumulator; 7],
    usage_details: [UsageAccumulator; 3],
    trend: Vec<TrendAccumulator>,
    provider_top: BTreeMap<i64, DimensionTopAccumulator>,
    model_top: BTreeMap<i64, DimensionTopAccumulator>,
    api_key_top: BTreeMap<i64, DimensionTopAccumulator>,
    source_top: BTreeMap<i64, DimensionTopAccumulator>,
    logical_top: BTreeMap<LogicalTopKey, TopAccumulator>,
    logical_labels: BTreeMap<i64, LatestLogicalLabel>,
    gaps: BTreeMap<(CostAnalysisGapCode, Option<UsageMeter>), u64>,
    comparison: ComparisonAccumulator,
}

impl CostAnalysisAccumulator {
    pub(crate) fn new(
        scope: NormalizedCostAnalysisScope,
        timezone: CostAnalysisTimezone,
        interval: CostAnalysisInterval,
        top_n: u16,
    ) -> Result<Self, CostAnalysisError> {
        validate_top_n(top_n)?;
        match (scope.currency_scope, scope.filters.currency_code.is_some()) {
            (super::CostAnalysisCurrencyScope::OverallCoverage, false)
            | (super::CostAnalysisCurrencyScope::SingleCurrency, true) => {}
            _ => {
                return Err(CostAnalysisError::InvalidRequest(
                    "currency scope is inconsistent".into(),
                ));
            }
        }
        let (_, buckets) = plan_cost_analysis_buckets(scope.range, timezone, interval)?;
        let selected_currency = scope.filters.currency_code.clone();
        Ok(Self {
            scope,
            top_n,
            scan_count: 0,
            request_coverage: RequestCoverageSummary::default(),
            rating_coverage: RatingCoverageSummary::default(),
            reported_coverage: ReportedCoverageSummary::default(),
            currencies: BTreeMap::new(),
            selected_currency,
            money: MoneyAccumulator::default(),
            usage_meters: [UsageAccumulator::default(); 7],
            usage_details: [UsageAccumulator::default(); 3],
            trend: buckets
                .into_iter()
                .map(|bucket| TrendAccumulator {
                    bucket,
                    request_count: 0,
                    rated_request_count: 0,
                    complete: CheckedPicoAccumulator::new(),
                    known: CheckedPicoAccumulator::new(),
                    usage_meters: [UsageAccumulator::default(); 7],
                    usage_details: [UsageAccumulator::default(); 3],
                })
                .collect(),
            provider_top: BTreeMap::new(),
            model_top: BTreeMap::new(),
            api_key_top: BTreeMap::new(),
            source_top: BTreeMap::new(),
            logical_top: BTreeMap::new(),
            logical_labels: BTreeMap::new(),
            gaps: BTreeMap::new(),
            comparison: ComparisonAccumulator::default(),
        })
    }

    pub(crate) fn fold(&mut self, row: &CostAnalysisKernelRow) -> Result<(), CostAnalysisError> {
        increment(&mut self.scan_count)?;
        if self.scan_count > MAX_QUERY_SCAN_ROWS {
            return Err(CostAnalysisError::QueryScopeTooLarge);
        }
        validate_kernel_row(row, self.scope.range)?;
        increment(&mut self.request_coverage.total_request_count)?;
        let non_billable = row.upstream_dispatched
            && (row.usage_billability == Some(UsageBillability::NotBillable)
                || row.rating_status == Some(RatingStatus::NotBillable));
        let billable = row.upstream_dispatched && !non_billable;
        if !row.upstream_dispatched {
            increment(&mut self.request_coverage.not_dispatched_request_count)?;
        } else if non_billable {
            increment(&mut self.request_coverage.non_billable_request_count)?;
        } else {
            increment(&mut self.request_coverage.dispatched_billable_request_count)?;
        }
        if row.local_currency_code.is_some() {
            increment(&mut self.request_coverage.assigned_currency_request_count)?;
        } else {
            increment(&mut self.request_coverage.unassigned_currency_request_count)?;
        }
        if billable {
            match row.rating_status {
                Some(RatingStatus::Rated) => {
                    increment(&mut self.rating_coverage.rated_request_count)?
                }
                Some(RatingStatus::PartiallyRated) => {
                    increment(&mut self.rating_coverage.partially_rated_request_count)?
                }
                Some(RatingStatus::Unrated) => {
                    increment(&mut self.rating_coverage.unrated_request_count)?
                }
                Some(RatingStatus::RatingFailed) => {
                    increment(&mut self.rating_coverage.rating_failed_request_count)?
                }
                Some(RatingStatus::NotBillable) => {
                    return Err(CostAnalysisError::ProjectionIntegrity);
                }
                None => increment(&mut self.rating_coverage.rating_evidence_missing_request_count)?,
            }
        }
        fold_reported_coverage(row, &mut self.reported_coverage)?;

        let known = known_amount(row)?;
        if let Some(currency) = row.local_currency_code.as_ref() {
            let partition = self.currencies.entry(currency.clone()).or_default();
            increment(&mut partition.request_count)?;
            if row.rating_status == Some(RatingStatus::Rated) {
                increment(&mut partition.rated_request_count)?;
            }
            if let Some((_, amount)) = known {
                partition.known.add(amount).map_err(money_error)?;
            }
        }

        for value in &row.usage_meters {
            self.usage_meters[value.meter.index()].add(value.quantity)?;
        }
        for value in &row.usage_details {
            self.usage_details[value.detail.index()].add(value.quantity)?;
        }
        let bucket_index = self
            .trend
            .partition_point(|bucket| bucket.bucket.bucket_end_ms <= row.cost_event_at);
        let bucket = self
            .trend
            .get_mut(bucket_index)
            .filter(|bucket| bucket.bucket.bucket_start_ms <= row.cost_event_at)
            .ok_or(CostAnalysisError::ProjectionIntegrity)?;
        increment(&mut bucket.request_count)?;
        if row.rating_status == Some(RatingStatus::Rated) {
            increment(&mut bucket.rated_request_count)?;
        }
        for value in &row.usage_meters {
            bucket.usage_meters[value.meter.index()].add(value.quantity)?;
        }
        for value in &row.usage_details {
            bucket.usage_details[value.detail.index()].add(value.quantity)?;
        }

        if self.selected_currency.is_some()
            && row.local_currency_code.as_ref() == self.selected_currency.as_ref()
        {
            if billable {
                increment(&mut self.money.billable_count)?;
            }
            if let Some((kind, amount)) = known {
                let index = contribution_index(kind);
                self.money.known.add(amount).map_err(money_error)?;
                self.money.contribution_amounts[index]
                    .add(amount)
                    .map_err(money_error)?;
                increment(&mut self.money.contribution_counts[index])?;
                bucket.known.add(amount).map_err(money_error)?;
                if kind == KnownCostContributionKind::CompleteRated {
                    self.money.complete.add(amount).map_err(money_error)?;
                    increment(&mut self.money.rated_count)?;
                    bucket.complete.add(amount).map_err(money_error)?;
                }
            }
            fold_top(&mut self.provider_top, row.provider.as_ref(), row, known)?;
            fold_top(&mut self.model_top, row.model.as_ref(), row, known)?;
            fold_top(&mut self.api_key_top, Some(&row.api_key), row, known)?;
            fold_top(&mut self.source_top, row.source.as_ref(), row, known)?;
            fold_logical_top(&mut self.logical_top, &mut self.logical_labels, row, known)?;
            fold_comparison(row, &mut self.comparison)?;
        }

        let mut request_gaps = BTreeSet::new();
        for gap in &row.gaps {
            request_gaps.insert((gap.code, gap.meter));
        }
        for key in request_gaps {
            increment(self.gaps.entry(key).or_default())?;
        }
        Ok(())
    }

    pub(crate) fn logical_model_ids(&self) -> Vec<i64> {
        self.logical_labels.keys().copied().collect()
    }

    pub(crate) fn finish(
        self,
        freshness: ProjectionFreshness,
        live_logical_model_ids: &BTreeSet<i64>,
    ) -> Result<CostAnalysisQueryResponse, CostAnalysisError> {
        let by_currency = self
            .currencies
            .into_iter()
            .map(|(currency_code, accumulator)| {
                Ok(CurrencyPartitionSummary {
                    currency_code,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros: accumulator.known.finalize_micros().map_err(money_error)?,
                })
            })
            .collect::<Result<Vec<_>, CostAnalysisError>>()?;
        let money = self
            .selected_currency
            .clone()
            .map(|currency_code| finish_money(currency_code, self.money))
            .transpose()?;
        let usage_meters = finish_usage_meters(self.usage_meters)?;
        let usage_details = finish_usage_details(self.usage_details)?;
        let trend = self
            .trend
            .into_iter()
            .map(|accumulator| finish_trend(accumulator, self.selected_currency.is_some()))
            .collect::<Result<Vec<_>, _>>()?;
        let top = if self.selected_currency.is_some() {
            let mut rows = Vec::new();
            finish_top(
                &mut rows,
                CostAnalysisTopDimension::Provider,
                self.provider_top,
                self.top_n,
            )?;
            finish_top(
                &mut rows,
                CostAnalysisTopDimension::Model,
                self.model_top,
                self.top_n,
            )?;
            finish_top(
                &mut rows,
                CostAnalysisTopDimension::ApiKey,
                self.api_key_top,
                self.top_n,
            )?;
            finish_top(
                &mut rows,
                CostAnalysisTopDimension::Source,
                self.source_top,
                self.top_n,
            )?;
            finish_logical_top(
                &mut rows,
                self.logical_top,
                self.logical_labels,
                live_logical_model_ids,
                self.top_n,
            )?;
            rows
        } else {
            Vec::new()
        };
        let gaps = self
            .gaps
            .into_iter()
            .map(|((code, meter), request_count)| GapDistributionRow {
                code,
                meter,
                request_count,
            })
            .collect();
        let reported_comparison = self
            .selected_currency
            .is_some()
            .then(|| finish_comparison(self.comparison))
            .transpose()?;

        Ok(CostAnalysisQueryResponse {
            scan_count: self.scan_count,
            scope: self.scope,
            freshness,
            request_coverage: self.request_coverage,
            rating_coverage: self.rating_coverage,
            reported_coverage: self.reported_coverage,
            by_currency,
            money,
            usage_meters,
            usage_details,
            trend,
            top,
            gaps,
            reported_comparison,
        })
    }
}

#[cfg(test)]
fn aggregate_cost_analysis(
    rows: &[CostAnalysisKernelRow],
    scope: NormalizedCostAnalysisScope,
    freshness: ProjectionFreshness,
    timezone: CostAnalysisTimezone,
    interval: CostAnalysisInterval,
    top_n: u16,
) -> Result<CostAnalysisQueryResponse, CostAnalysisError> {
    if u64::try_from(rows.len()).unwrap_or(u64::MAX) > MAX_QUERY_SCAN_ROWS {
        return Err(CostAnalysisError::QueryScopeTooLarge);
    }
    let mut accumulator = CostAnalysisAccumulator::new(scope, timezone, interval, top_n)?;
    for row in rows {
        accumulator.fold(row)?;
    }
    let live_logical_model_ids = rows
        .iter()
        .filter_map(|row| row.logical_model_id)
        .collect::<BTreeSet<_>>();
    accumulator.finish(freshness, &live_logical_model_ids)
}

fn validate_kernel_row(
    row: &CostAnalysisKernelRow,
    range: CostAnalysisTimeRange,
) -> Result<(), CostAnalysisError> {
    if row.request_record_id <= 0
        || row.api_key.id <= 0
        || row.provider.as_ref().is_some_and(|value| value.id <= 0)
        || row.model.as_ref().is_some_and(|value| value.id <= 0)
        || row.source.as_ref().is_some_and(|value| value.id <= 0)
        || row.logical_model_id.is_some_and(|value| value <= 0)
        || row.cost_event_at < range.start_time
        || row.cost_event_at >= range.end_time
        || row.calculated_amount_picos.is_some_and(|value| value < 0)
        || row
            .known_subtotal_amount_picos
            .is_some_and(|value| value < 0)
        || row.reported_amount_picos.is_some_and(|value| value < 0)
    {
        return Err(CostAnalysisError::ProjectionIntegrity);
    }
    match row.requested_model_namespace {
        RequestedModelNamespace::Logical => match (
            row.logical_model_id,
            row.logical_model_public_name.as_deref(),
        ) {
            (Some(_), Some(label)) if !label.is_empty() => {}
            (None, None) => {}
            _ => return Err(CostAnalysisError::ProjectionIntegrity),
        },
        RequestedModelNamespace::Direct | RequestedModelNamespace::Unknown => {
            if row.logical_model_id.is_some() || row.logical_model_public_name.is_some() {
                return Err(CostAnalysisError::ProjectionIntegrity);
            }
        }
    }
    Ok(())
}

fn fold_reported_coverage(
    row: &CostAnalysisKernelRow,
    coverage: &mut ReportedCoverageSummary,
) -> Result<(), CostAnalysisError> {
    if row.reported_profile == ReportedCostProfile::None {
        return Ok(());
    }
    increment(&mut coverage.configured_request_count)?;
    match row.reported_state {
        ReportedCostState::Absent => increment(&mut coverage.missing_reported_request_count)?,
        ReportedCostState::Invalid => increment(&mut coverage.invalid_reported_request_count)?,
        ReportedCostState::Reported => {
            if row.reported_amount_picos.is_none() || row.reported_currency_code.is_none() {
                return Err(CostAnalysisError::ProjectionIntegrity);
            }
            increment(&mut coverage.valid_reported_request_count)?;
        }
    }
    if comparable(row) {
        increment(&mut coverage.comparable_request_count)?;
    }
    Ok(())
}

fn known_amount(
    row: &CostAnalysisKernelRow,
) -> Result<Option<(KnownCostContributionKind, i64)>, CostAnalysisError> {
    match row.rating_status {
        Some(RatingStatus::Rated) => row
            .calculated_amount_picos
            .map(|amount| (KnownCostContributionKind::CompleteRated, amount))
            .ok_or(CostAnalysisError::ProjectionIntegrity)
            .map(Some),
        Some(RatingStatus::PartiallyRated) => Ok(row
            .known_subtotal_amount_picos
            .map(|amount| (KnownCostContributionKind::PartiallyRatedKnown, amount))),
        Some(RatingStatus::RatingFailed) => Ok(row
            .known_subtotal_amount_picos
            .map(|amount| (KnownCostContributionKind::RatingFailedKnown, amount))),
        Some(RatingStatus::Unrated | RatingStatus::NotBillable) | None => Ok(None),
    }
}

fn contribution_index(kind: KnownCostContributionKind) -> usize {
    match kind {
        KnownCostContributionKind::CompleteRated => 0,
        KnownCostContributionKind::PartiallyRatedKnown => 1,
        KnownCostContributionKind::RatingFailedKnown => 2,
    }
}

fn finish_money(
    currency_code: CurrencyCode,
    accumulator: MoneyAccumulator,
) -> Result<CostMoneySummary, CostAnalysisError> {
    let kinds = [
        KnownCostContributionKind::CompleteRated,
        KnownCostContributionKind::PartiallyRatedKnown,
        KnownCostContributionKind::RatingFailedKnown,
    ];
    let mut contributions = Vec::with_capacity(kinds.len());
    for (index, kind) in kinds.into_iter().enumerate() {
        contributions.push(KnownCostContribution {
            kind,
            request_count: accumulator.contribution_counts[index],
            amount_micros: accumulator.contribution_amounts[index]
                .finalize_micros()
                .map_err(money_error)?,
        });
    }
    Ok(CostMoneySummary {
        currency_code,
        contributions,
        complete_cost_micros: accumulator
            .complete
            .finalize_micros()
            .map_err(money_error)?,
        known_cost_micros: accumulator.known.finalize_micros().map_err(money_error)?,
        average_rated_cost_micros: accumulator
            .complete
            .average_micros(accumulator.rated_count)
            .map_err(money_error)?,
        known_cost_per_billable_request_micros: accumulator
            .known
            .average_micros(accumulator.billable_count)
            .map_err(money_error)?,
    })
}

fn finish_usage_meters(
    accumulators: [UsageAccumulator; 7],
) -> Result<Vec<UsageMeterAggregate>, CostAnalysisError> {
    UsageMeter::ALL
        .into_iter()
        .map(|meter| {
            Ok(UsageMeterAggregate {
                meter,
                value: accumulators[meter.index()].finish()?,
            })
        })
        .collect()
}

fn finish_usage_details(
    accumulators: [UsageAccumulator; 3],
) -> Result<Vec<UsageDetailAggregate>, CostAnalysisError> {
    UsageDetail::ALL
        .into_iter()
        .map(|detail| {
            Ok(UsageDetailAggregate {
                detail,
                value: accumulators[detail.index()].finish()?,
            })
        })
        .collect()
}

fn finish_trend(
    accumulator: TrendAccumulator,
    include_money: bool,
) -> Result<CostAnalysisTrendPoint, CostAnalysisError> {
    Ok(CostAnalysisTrendPoint {
        bucket: accumulator.bucket,
        request_count: accumulator.request_count,
        rated_request_count: accumulator.rated_request_count,
        complete_cost_micros: include_money
            .then(|| accumulator.complete.finalize_micros().map_err(money_error))
            .transpose()?,
        known_cost_micros: include_money
            .then(|| accumulator.known.finalize_micros().map_err(money_error))
            .transpose()?,
        usage_meters: finish_usage_meters(accumulator.usage_meters)?,
        usage_details: finish_usage_details(accumulator.usage_details)?,
    })
}

fn fold_top(
    target: &mut BTreeMap<i64, DimensionTopAccumulator>,
    dimension: Option<&CostAnalysisDimensionValue>,
    row: &CostAnalysisKernelRow,
    known: Option<(KnownCostContributionKind, i64)>,
) -> Result<(), CostAnalysisError> {
    let Some(dimension) = dimension else {
        return Ok(());
    };
    let accumulator = target
        .entry(dimension.id)
        .or_insert_with(|| DimensionTopAccumulator {
            latest_event_key: dimension.event_key,
            snapshot_label: dimension.snapshot_label.clone(),
            totals: TopAccumulator::default(),
        });
    if dimension.event_key > accumulator.latest_event_key {
        accumulator.latest_event_key = dimension.event_key;
        accumulator.snapshot_label = dimension.snapshot_label.clone();
    }
    increment(&mut accumulator.totals.request_count)?;
    if row.rating_status == Some(RatingStatus::Rated) {
        increment(&mut accumulator.totals.rated_request_count)?;
    }
    if let Some((_, amount)) = known {
        accumulator.totals.known.add(amount).map_err(money_error)?;
        increment(&mut accumulator.totals.known_value_count)?;
    }
    Ok(())
}

fn finish_top(
    output: &mut Vec<CostAnalysisTopRow>,
    dimension: CostAnalysisTopDimension,
    values: BTreeMap<i64, DimensionTopAccumulator>,
    top_n: u16,
) -> Result<(), CostAnalysisError> {
    let mut rows = values
        .into_iter()
        .map(|(id, accumulator)| {
            let snapshot_label = accumulator.snapshot_label;
            let accumulator = accumulator.totals;
            let known_cost_micros = accumulator.known.finalize_micros().map_err(money_error)?;
            Ok(match dimension {
                CostAnalysisTopDimension::Provider => CostAnalysisTopRow::Provider {
                    id,
                    snapshot_label,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros,
                },
                CostAnalysisTopDimension::Model => CostAnalysisTopRow::Model {
                    id,
                    snapshot_label,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros,
                },
                CostAnalysisTopDimension::ApiKey => CostAnalysisTopRow::ApiKey {
                    id,
                    snapshot_label,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros,
                },
                CostAnalysisTopDimension::Source => CostAnalysisTopRow::Source {
                    id,
                    snapshot_label,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros,
                },
                CostAnalysisTopDimension::LogicalModel => {
                    return Err(CostAnalysisError::ProjectionIntegrity);
                }
            })
        })
        .collect::<Result<Vec<_>, CostAnalysisError>>()?;
    rows.sort_by(|left, right| {
        right
            .known_cost_micros()
            .cmp(&left.known_cost_micros())
            .then_with(|| physical_top_identity(left).cmp(&physical_top_identity(right)))
    });
    rows.truncate(usize::from(top_n));
    output.extend(rows);
    Ok(())
}

fn physical_top_identity(row: &CostAnalysisTopRow) -> (&str, i64) {
    match row {
        CostAnalysisTopRow::Provider {
            id, snapshot_label, ..
        }
        | CostAnalysisTopRow::Model {
            id, snapshot_label, ..
        }
        | CostAnalysisTopRow::ApiKey {
            id, snapshot_label, ..
        }
        | CostAnalysisTopRow::Source {
            id, snapshot_label, ..
        } => (snapshot_label, *id),
        CostAnalysisTopRow::LogicalModel { .. } => ("", 0),
    }
}

fn fold_logical_top(
    target: &mut BTreeMap<LogicalTopKey, TopAccumulator>,
    labels: &mut BTreeMap<i64, LatestLogicalLabel>,
    row: &CostAnalysisKernelRow,
    known: Option<(KnownCostContributionKind, i64)>,
) -> Result<(), CostAnalysisError> {
    let key = match row.requested_model_namespace {
        RequestedModelNamespace::Direct => LogicalTopKey::Direct,
        RequestedModelNamespace::Unknown => LogicalTopKey::Unknown,
        RequestedModelNamespace::Logical => match row.logical_model_id {
            Some(id) => {
                let snapshot_label = row
                    .logical_model_public_name
                    .as_ref()
                    .filter(|label| !label.is_empty())
                    .ok_or(CostAnalysisError::ProjectionIntegrity)?;
                let event_key = (row.cost_event_at, row.request_record_id);
                let latest = labels.entry(id).or_insert_with(|| LatestLogicalLabel {
                    event_key,
                    snapshot_label: snapshot_label.clone(),
                });
                if event_key > latest.event_key {
                    latest.event_key = event_key;
                    latest.snapshot_label = snapshot_label.clone();
                }
                LogicalTopKey::LogicalModel(id)
            }
            None => LogicalTopKey::UnresolvedLogical,
        },
    };
    let accumulator = target.entry(key).or_default();
    increment(&mut accumulator.request_count)?;
    if row.rating_status == Some(RatingStatus::Rated) {
        increment(&mut accumulator.rated_request_count)?;
    }
    if let Some((_, amount)) = known {
        accumulator.known.add(amount).map_err(money_error)?;
        increment(&mut accumulator.known_value_count)?;
    }
    Ok(())
}

fn finish_logical_top(
    output: &mut Vec<CostAnalysisTopRow>,
    values: BTreeMap<LogicalTopKey, TopAccumulator>,
    labels: BTreeMap<i64, LatestLogicalLabel>,
    live_logical_model_ids: &BTreeSet<i64>,
    top_n: u16,
) -> Result<(), CostAnalysisError> {
    let mut rows = values
        .into_iter()
        .filter(|(_, accumulator)| accumulator.known_value_count > 0)
        .map(|(key, accumulator)| {
            let bucket = match key {
                LogicalTopKey::LogicalModel(id) => {
                    let label = labels
                        .get(&id)
                        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
                    CostAnalysisLogicalBucket::logical_model(
                        id,
                        label.snapshot_label.clone(),
                        live_logical_model_ids.contains(&id),
                    )
                    .map_err(|_| CostAnalysisError::ProjectionIntegrity)?
                }
                LogicalTopKey::Direct => CostAnalysisLogicalBucket::Direct,
                LogicalTopKey::UnresolvedLogical => CostAnalysisLogicalBucket::UnresolvedLogical,
                LogicalTopKey::Unknown => CostAnalysisLogicalBucket::Unknown,
            };
            Ok((
                key,
                CostAnalysisTopRow::LogicalModel {
                    bucket,
                    request_count: accumulator.request_count,
                    rated_request_count: accumulator.rated_request_count,
                    known_cost_micros: accumulator.known.finalize_micros().map_err(money_error)?,
                },
            ))
        })
        .collect::<Result<Vec<_>, CostAnalysisError>>()?;
    rows.sort_by(|(left_key, left), (right_key, right)| {
        right
            .known_cost_micros()
            .cmp(&left.known_cost_micros())
            .then_with(|| left_key.cmp(right_key))
    });
    rows.truncate(usize::from(top_n));
    output.extend(rows.into_iter().map(|(_, row)| row));
    Ok(())
}

fn comparable(row: &CostAnalysisKernelRow) -> bool {
    row.rating_status == Some(RatingStatus::Rated)
        && row.calculated_amount_picos.is_some()
        && row.reported_profile != ReportedCostProfile::None
        && row.reported_state == ReportedCostState::Reported
        && row.reported_amount_picos.is_some()
        && row.local_currency_code.is_some()
        && row.local_currency_code == row.reported_currency_code
}

fn fold_comparison(
    row: &CostAnalysisKernelRow,
    accumulator: &mut ComparisonAccumulator,
) -> Result<(), CostAnalysisError> {
    if !comparable(row) {
        return Ok(());
    }
    let local = row
        .calculated_amount_picos
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    let reported = row
        .reported_amount_picos
        .ok_or(CostAnalysisError::ProjectionIntegrity)?;
    increment(&mut accumulator.comparable_request_count)?;
    accumulator.local.add(local).map_err(money_error)?;
    accumulator.reported.add(reported).map_err(money_error)?;
    let absolute = i128::from(reported)
        .checked_sub(i128::from(local))
        .and_then(i128::checked_abs)
        .ok_or(CostAnalysisError::AmountOutOfRange)?;
    accumulator
        .absolute_difference
        .add_i128(absolute)
        .map_err(money_error)
}

fn finish_comparison(
    accumulator: ComparisonAccumulator,
) -> Result<ReportedComparisonSummary, CostAnalysisError> {
    let difference = accumulator
        .reported
        .total_picos()
        .checked_sub(accumulator.local.total_picos())
        .ok_or(CostAnalysisError::AmountOutOfRange)?;
    let mut difference_accumulator = CheckedPicoAccumulator::new();
    difference_accumulator
        .add_i128(difference)
        .map_err(money_error)?;
    Ok(ReportedComparisonSummary {
        comparable_request_count: accumulator.comparable_request_count,
        local_cost_micros: accumulator.local.finalize_micros().map_err(money_error)?,
        reported_cost_micros: accumulator
            .reported
            .finalize_micros()
            .map_err(money_error)?,
        difference_micros: difference_accumulator
            .finalize_micros()
            .map_err(money_error)?,
        absolute_difference_micros: accumulator
            .absolute_difference
            .finalize_micros()
            .map_err(money_error)?,
        relative_difference_ppm: finalize_relative_difference_ppm(
            accumulator.local,
            accumulator.reported,
        )
        .map_err(money_error)?,
    })
}

fn increment(value: &mut u64) -> Result<(), CostAnalysisError> {
    *value = value
        .checked_add(1)
        .ok_or(CostAnalysisError::AmountOutOfRange)?;
    Ok(())
}

fn money_error(_: MoneyOutputError) -> CostAnalysisError {
    CostAnalysisError::AmountOutOfRange
}

#[cfg(test)]
mod tests {
    use super::*;
    use {
        crate::service::cost_analysis::CostAnalysisCurrencyScope,
        cyder_domain::cost::analysis::CostAnalysisFilter,
    };

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn dimension(id: i64, label: &str) -> CostAnalysisDimensionValue {
        CostAnalysisDimensionValue {
            id,
            snapshot_label: label.into(),
            event_key: (0, id),
        }
    }

    fn row(id: i64, event: i64) -> CostAnalysisKernelRow {
        CostAnalysisKernelRow {
            request_record_id: id,
            cost_event_at: event,
            upstream_dispatched: true,
            api_key: dimension(100 + id, &format!("Key {id}")),
            provider: Some(dimension(1, "Primary")),
            model: Some(dimension(10, "Model")),
            source: Some(dimension(20, "Source")),
            requested_model_namespace: RequestedModelNamespace::Direct,
            logical_model_id: None,
            logical_model_public_name: None,
            usage_billability: Some(UsageBillability::Billable),
            rating_status: Some(RatingStatus::Rated),
            local_currency_code: Some(currency("USD")),
            calculated_amount_picos: Some(2_000_000),
            known_subtotal_amount_picos: None,
            usage_meters: vec![CostAnalysisKernelUsageMeter {
                meter: UsageMeter::TokenUncachedInput,
                quantity: Some(10),
            }],
            usage_details: vec![CostAnalysisKernelUsageDetail {
                detail: UsageDetail::ReasoningOutputTokens,
                quantity: Some(100),
            }],
            reported_profile: ReportedCostProfile::OpenrouterUsageCostUsd,
            reported_state: ReportedCostState::Reported,
            reported_currency_code: Some(currency("USD")),
            reported_amount_picos: Some(3_000_000),
            usd_coverage: None,
            usd_amount_picos: None,
            gaps: vec![
                CostAnalysisKernelGap {
                    code: CostAnalysisGapCode::MissingPrice,
                    meter: Some(UsageMeter::TokenOutput),
                },
                CostAnalysisKernelGap {
                    code: CostAnalysisGapCode::MissingPrice,
                    meter: Some(UsageMeter::TokenOutput),
                },
            ],
        }
    }

    fn scope(start: i64, end: i64, selected: Option<&str>) -> NormalizedCostAnalysisScope {
        let mut filters = CostAnalysisFilter::default();
        filters.currency_code = selected.map(currency);
        NormalizedCostAnalysisScope {
            range: CostAnalysisTimeRange::try_new(start, end).unwrap(),
            effective_timezone: "UTC".into(),
            filters,
            currency_scope: if selected.is_some() {
                CostAnalysisCurrencyScope::SingleCurrency
            } else {
                CostAnalysisCurrencyScope::OverallCoverage
            },
        }
    }

    fn freshness(now: i64) -> ProjectionFreshness {
        ProjectionFreshness {
            source_watermark_at: Some(now),
            projected_watermark_at: Some(now),
            freshness_lag_ms: 0,
            generated_at: now,
        }
    }

    #[test]
    fn coverage_currency_money_usage_top_gap_and_comparison_are_exact_and_order_independent() {
        let start = 1_700_000_000_000;
        let mut rows = vec![row(1, start + 1_000)];
        let mut partial = row(2, start + 2_000);
        partial.rating_status = Some(RatingStatus::PartiallyRated);
        partial.calculated_amount_picos = None;
        partial.known_subtotal_amount_picos = Some(1_000_000);
        partial.provider = Some(dimension(2, "Alpha"));
        partial.reported_state = ReportedCostState::Absent;
        partial.reported_currency_code = None;
        partial.reported_amount_picos = None;
        rows.push(partial);
        let mut failed = row(3, start + 3_000);
        failed.rating_status = Some(RatingStatus::RatingFailed);
        failed.calculated_amount_picos = None;
        failed.known_subtotal_amount_picos = Some(1_000_000);
        failed.provider = Some(dimension(3, "Beta"));
        failed.reported_state = ReportedCostState::Invalid;
        failed.reported_currency_code = None;
        failed.reported_amount_picos = None;
        rows.push(failed);
        let mut cny = row(4, start + 4_000);
        cny.rating_status = Some(RatingStatus::Unrated);
        cny.local_currency_code = Some(currency("CNY"));
        cny.calculated_amount_picos = None;
        cny.reported_profile = ReportedCostProfile::None;
        cny.reported_state = ReportedCostState::Absent;
        cny.reported_currency_code = None;
        cny.reported_amount_picos = None;
        rows.push(cny);
        let mut not_billable = row(5, start + 5_000);
        not_billable.usage_billability = Some(UsageBillability::Billable);
        not_billable.rating_status = Some(RatingStatus::NotBillable);
        not_billable.calculated_amount_picos = None;
        not_billable.reported_profile = ReportedCostProfile::None;
        not_billable.reported_state = ReportedCostState::Absent;
        not_billable.reported_currency_code = None;
        not_billable.reported_amount_picos = None;
        rows.push(not_billable);
        let mut not_dispatched = row(6, start + 6_000);
        not_dispatched.upstream_dispatched = false;
        not_dispatched.usage_billability = None;
        not_dispatched.rating_status = None;
        not_dispatched.local_currency_code = None;
        not_dispatched.calculated_amount_picos = None;
        not_dispatched.reported_profile = ReportedCostProfile::None;
        not_dispatched.reported_state = ReportedCostState::Absent;
        not_dispatched.reported_currency_code = None;
        not_dispatched.reported_amount_picos = None;
        rows.push(not_dispatched);
        let mut missing_rating = row(7, start + 7_000);
        missing_rating.rating_status = None;
        missing_rating.local_currency_code = None;
        missing_rating.calculated_amount_picos = None;
        missing_rating.reported_profile = ReportedCostProfile::None;
        missing_rating.reported_state = ReportedCostState::Absent;
        missing_rating.reported_currency_code = None;
        missing_rating.reported_amount_picos = None;
        missing_rating.usage_meters[0].quantity = None;
        missing_rating.gaps = vec![CostAnalysisKernelGap {
            code: CostAnalysisGapCode::RatingEvidenceMissing,
            meter: None,
        }];
        rows.push(missing_rating);

        let overall = aggregate_cost_analysis(
            &rows,
            scope(start, start + 60_000, None),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap();
        assert_eq!(
            overall.request_coverage,
            RequestCoverageSummary {
                total_request_count: 7,
                dispatched_billable_request_count: 5,
                non_billable_request_count: 1,
                not_dispatched_request_count: 1,
                assigned_currency_request_count: 5,
                unassigned_currency_request_count: 2,
            }
        );
        assert_eq!(overall.rating_coverage.rated_request_count, 1);
        assert_eq!(overall.rating_coverage.partially_rated_request_count, 1);
        assert_eq!(overall.rating_coverage.unrated_request_count, 1);
        assert_eq!(overall.rating_coverage.rating_failed_request_count, 1);
        assert_eq!(
            overall
                .rating_coverage
                .rating_evidence_missing_request_count,
            1
        );
        assert_eq!(overall.by_currency.len(), 2);
        assert!(overall.money.is_none());
        assert!(overall.top.is_empty());
        assert!(
            overall
                .trend
                .iter()
                .all(|point| point.known_cost_micros.is_none())
        );
        assert_eq!(
            overall
                .gaps
                .iter()
                .find(|gap| gap.code == CostAnalysisGapCode::MissingPrice)
                .unwrap()
                .request_count,
            6,
            "duplicate gaps within one request count once"
        );

        let usd_rows = rows
            .iter()
            .filter(|row| row.local_currency_code.as_ref() == Some(&currency("USD")))
            .cloned()
            .collect::<Vec<_>>();
        let selected_scope = scope(start, start + 60_000, Some("USD"));
        let selected = aggregate_cost_analysis(
            &usd_rows,
            selected_scope.clone(),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap();
        let money = selected.money.as_ref().unwrap();
        assert_eq!(money.complete_cost_micros, 2);
        assert_eq!(money.known_cost_micros, 4);
        assert_eq!(money.average_rated_cost_micros, Some(2));
        assert_eq!(money.known_cost_per_billable_request_micros, Some(1));
        assert_eq!(
            money
                .contributions
                .iter()
                .map(|value| (value.kind, value.request_count, value.amount_micros))
                .collect::<Vec<_>>(),
            vec![
                (KnownCostContributionKind::CompleteRated, 1, 2),
                (KnownCostContributionKind::PartiallyRatedKnown, 1, 1),
                (KnownCostContributionKind::RatingFailedKnown, 1, 1),
            ]
        );
        assert_eq!(selected.reported_coverage.configured_request_count, 3);
        assert_eq!(selected.reported_coverage.valid_reported_request_count, 1);
        assert_eq!(selected.reported_coverage.missing_reported_request_count, 1);
        assert_eq!(selected.reported_coverage.invalid_reported_request_count, 1);
        assert_eq!(selected.reported_coverage.comparable_request_count, 1);
        assert_eq!(
            selected.reported_comparison,
            Some(ReportedComparisonSummary {
                comparable_request_count: 1,
                local_cost_micros: 2,
                reported_cost_micros: 3,
                difference_micros: 1,
                absolute_difference_micros: 1,
                relative_difference_ppm: Some(500_000),
            })
        );
        let provider_labels = selected
            .top
            .iter()
            .filter_map(|row| match row {
                CostAnalysisTopRow::Provider { snapshot_label, .. } => {
                    Some(snapshot_label.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(provider_labels, ["Primary", "Alpha", "Beta"]);
        assert_eq!(selected.usage_meters[0].value.known_sum, Some(40));
        assert_eq!(selected.usage_meters[0].value.known_value_count, 4);
        assert_eq!(selected.usage_meters[0].value.applicable_value_count, 4);
        assert_eq!(selected.usage_meters[1].value.known_sum, None);
        assert_eq!(selected.usage_details[0].value.known_sum, Some(400));

        let mut batched = CostAnalysisAccumulator::new(
            selected_scope.clone(),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap();
        for batch in usd_rows.chunks(2) {
            for row in batch {
                batched.fold(row).unwrap();
            }
        }
        assert_eq!(
            batched.finish(freshness(start), &BTreeSet::new()).unwrap(),
            selected
        );

        let mut reversed = usd_rows.clone();
        reversed.reverse();
        assert_eq!(
            aggregate_cost_analysis(
                &reversed,
                selected_scope,
                freshness(start),
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Minute,
                5,
            )
            .unwrap(),
            selected
        );
    }

    #[test]
    fn r54_cost_logical_top_is_stable_typed_and_money_neutral_across_identity_changes() {
        let start = 1_700_050_000_000;
        let mut logical_old = row(1, start + 1_000);
        logical_old.requested_model_namespace = RequestedModelNamespace::Logical;
        logical_old.logical_model_id = Some(7);
        logical_old.logical_model_public_name = Some("Logical Old".into());

        let mut logical_renamed = row(2, start + 2_000);
        logical_renamed.requested_model_namespace = RequestedModelNamespace::Logical;
        logical_renamed.logical_model_id = Some(7);
        logical_renamed.logical_model_public_name = Some("Logical Renamed".into());
        logical_renamed.calculated_amount_picos = Some(4_000_000);
        logical_renamed.provider = Some(dimension(2, "Switched Provider"));
        logical_renamed.model = Some(dimension(11, "Switched Model"));

        let mut logical_same_time_winner = row(3, start + 2_000);
        logical_same_time_winner.requested_model_namespace = RequestedModelNamespace::Logical;
        logical_same_time_winner.logical_model_id = Some(7);
        logical_same_time_winner.logical_model_public_name = Some("Logical Tie Winner".into());
        logical_same_time_winner.rating_status = Some(RatingStatus::Unrated);
        logical_same_time_winner.calculated_amount_picos = None;

        let direct = row(4, start + 3_000);
        let mut unknown = row(5, start + 4_000);
        unknown.requested_model_namespace = RequestedModelNamespace::Unknown;

        let mut unresolved_pre_send = row(6, start + 5_000);
        unresolved_pre_send.requested_model_namespace = RequestedModelNamespace::Logical;
        unresolved_pre_send.upstream_dispatched = false;
        unresolved_pre_send.usage_billability = None;
        unresolved_pre_send.rating_status = None;
        unresolved_pre_send.calculated_amount_picos = None;

        let mut unresolved_with_cost = row(7, start + 6_000);
        unresolved_with_cost.requested_model_namespace = RequestedModelNamespace::Logical;

        let mut deleted = row(8, start + 7_000);
        deleted.requested_model_namespace = RequestedModelNamespace::Logical;
        deleted.logical_model_id = Some(8);
        deleted.logical_model_public_name = Some("Deleted Logical".into());

        let rows = vec![
            logical_old,
            logical_renamed,
            logical_same_time_winner,
            direct,
            unknown,
            unresolved_pre_send.clone(),
            unresolved_with_cost,
            deleted,
        ];
        let selected_scope = scope(start, start + 60_000, Some("USD"));
        let mut accumulator = CostAnalysisAccumulator::new(
            selected_scope.clone(),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            10,
        )
        .unwrap();
        for value in &rows {
            accumulator.fold(value).unwrap();
        }
        let response = accumulator
            .finish(freshness(start), &BTreeSet::from([7]))
            .unwrap();
        let logical_rows = response
            .top
            .iter()
            .filter_map(|value| match value {
                CostAnalysisTopRow::LogicalModel {
                    bucket,
                    request_count,
                    known_cost_micros,
                    ..
                } => Some((bucket, *request_count, *known_cost_micros)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(logical_rows.len(), 5);
        assert!(logical_rows.iter().any(|(bucket, count, amount)| {
            matches!(
                bucket,
                CostAnalysisLogicalBucket::LogicalModel {
                    logical_model_id: 7,
                    snapshot_label,
                    exists: true,
                } if snapshot_label == "Logical Tie Winner"
            ) && *count == 3
                && *amount == 6
        }));
        assert!(logical_rows.iter().any(|(bucket, count, amount)| {
            matches!(
                bucket,
                CostAnalysisLogicalBucket::LogicalModel {
                    logical_model_id: 8,
                    snapshot_label,
                    exists: false,
                } if snapshot_label == "Deleted Logical"
            ) && *count == 1
                && *amount == 2
        }));
        assert!(logical_rows.iter().any(|(bucket, count, _)| {
            **bucket == CostAnalysisLogicalBucket::UnresolvedLogical && *count == 2
        }));
        assert!(
            logical_rows
                .iter()
                .any(|(bucket, _, _)| **bucket == CostAnalysisLogicalBucket::Direct)
        );
        assert!(
            logical_rows
                .iter()
                .any(|(bucket, _, _)| **bucket == CostAnalysisLogicalBucket::Unknown)
        );
        assert!(
            serde_json::to_string(&logical_rows)
                .unwrap()
                .contains("LOGICAL_MODEL")
        );
        assert!(
            !serde_json::to_string(&logical_rows)
                .unwrap()
                .contains("\"id\":0")
        );

        let no_money = aggregate_cost_analysis(
            &[unresolved_pre_send],
            selected_scope.clone(),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            10,
        )
        .unwrap();
        assert!(
            !no_money
                .top
                .iter()
                .any(|value| value.dimension() == CostAnalysisTopDimension::LogicalModel)
        );

        let mut baseline = rows.clone();
        for value in &mut baseline {
            value.requested_model_namespace = RequestedModelNamespace::Direct;
            value.logical_model_id = None;
            value.logical_model_public_name = None;
        }
        let baseline = aggregate_cost_analysis(
            &baseline,
            selected_scope.clone(),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            10,
        )
        .unwrap();
        assert_eq!(response.request_coverage, baseline.request_coverage);
        assert_eq!(response.rating_coverage, baseline.rating_coverage);
        assert_eq!(response.by_currency, baseline.by_currency);
        assert_eq!(response.money, baseline.money);
        assert_eq!(response.usage_meters, baseline.usage_meters);
        assert_eq!(response.usage_details, baseline.usage_details);
        assert_eq!(response.trend, baseline.trend);
        assert_eq!(response.gaps, baseline.gaps);
        assert_eq!(response.reported_comparison, baseline.reported_comparison);
        let physical = |response: &CostAnalysisQueryResponse| {
            response
                .top
                .iter()
                .filter(|value| value.dimension() != CostAnalysisTopDimension::LogicalModel)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(physical(&response), physical(&baseline));

        let mut reversed = rows;
        reversed.reverse();
        let mut reversed_accumulator = CostAnalysisAccumulator::new(
            selected_scope,
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            10,
        )
        .unwrap();
        for value in &reversed {
            reversed_accumulator.fold(value).unwrap();
        }
        assert_eq!(
            reversed_accumulator
                .finish(freshness(start), &BTreeSet::from([7]))
                .unwrap(),
            response
        );
    }

    #[test]
    fn physical_rename_uses_last_interval_request_without_splitting_the_root() {
        let start = 1_700_060_000_000;
        let mut old = row(1, start + 1_000);
        old.provider = Some(CostAnalysisDimensionValue {
            id: 7,
            snapshot_label: "Old Provider".into(),
            event_key: (old.cost_event_at, old.request_record_id),
        });
        let mut renamed = row(2, start + 2_000);
        renamed.provider = Some(CostAnalysisDimensionValue {
            id: 7,
            snapshot_label: "Renamed Provider".into(),
            event_key: (renamed.cost_event_at, renamed.request_record_id),
        });
        let response = aggregate_cost_analysis(
            &[renamed, old],
            scope(start, start + 60_000, Some("USD")),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap();
        let providers = response
            .top
            .into_iter()
            .filter_map(|row| match row {
                CostAnalysisTopRow::Provider {
                    id,
                    snapshot_label,
                    request_count,
                    ..
                } => Some((id, snapshot_label, request_count)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(providers, vec![(7, "Renamed Provider".into(), 2)]);
    }

    #[test]
    fn explicit_zero_and_overflow_fail_closed_without_partial_output() {
        let start = 1_700_100_000_000;
        let mut zero = row(1, start + 1_000);
        zero.calculated_amount_picos = Some(0);
        zero.reported_amount_picos = Some(1_000_000);
        let response = aggregate_cost_analysis(
            &[zero],
            scope(start, start + 60_000, Some("USD")),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap();
        let comparison = response.reported_comparison.unwrap();
        assert_eq!(comparison.local_cost_micros, 0);
        assert_eq!(comparison.difference_micros, 1);
        assert_eq!(comparison.relative_difference_ppm, None);

        let mut positive = row(2, start + 2_000);
        positive.calculated_amount_picos = Some(4_000_000);
        positive.reported_amount_picos = Some(1_000_000);
        let weighted = aggregate_cost_analysis(
            &[row(1, start + 1_000), positive],
            scope(start, start + 60_000, Some("USD")),
            freshness(start),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            CostAnalysisInterval::Minute,
            5,
        )
        .unwrap()
        .reported_comparison
        .unwrap();
        assert_eq!(weighted.local_cost_micros, 6);
        assert_eq!(weighted.reported_cost_micros, 4);
        assert_eq!(weighted.difference_micros, -2);
        assert_eq!(weighted.absolute_difference_micros, 4);
        assert_eq!(weighted.relative_difference_ppm, Some(-333_333));

        let unsafe_rows = (1..=977)
            .map(|id| {
                let mut row = row(id, start + 1_000);
                row.calculated_amount_picos = Some(i64::MAX);
                row
            })
            .collect::<Vec<_>>();
        assert_eq!(
            aggregate_cost_analysis(
                &unsafe_rows,
                scope(start, start + 60_000, Some("USD")),
                freshness(start),
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Minute,
                5,
            ),
            Err(CostAnalysisError::AmountOutOfRange)
        );

        let mut first = row(1, start + 1_000);
        first.usage_meters[0].quantity = Some(i64::MAX);
        let mut second = row(2, start + 2_000);
        second.usage_meters[0].quantity = Some(i64::MAX);
        assert_eq!(
            aggregate_cost_analysis(
                &[first, second],
                scope(start, start + 60_000, None),
                freshness(start),
                CostAnalysisTimezone::parse("UTC").unwrap(),
                CostAnalysisInterval::Minute,
                5,
            ),
            Err(CostAnalysisError::AmountOutOfRange)
        );
    }
}
