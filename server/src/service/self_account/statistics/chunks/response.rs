use super::super::response::{CacheRatio, GroupIdentity, OutputRate, Ratio, TokenValue, Wallet};
use super::*;

#[derive(Debug, Serialize)]
pub(crate) struct ResolvedTime {
    pub time: SelfStatisticsTimeSelection,
    pub timezone: String,
    pub as_of_ms: i64,
    pub current: StatisticsRange,
    pub previous: Option<StatisticsRange>,
    pub previous_unavailable: Option<ComparisonPreviousUnavailable>,
    pub granularity: StatisticsGranularity,
    pub adjustments: ComparisonAdjustments,
}
impl From<&SelfStatisticsTimePlan> for ResolvedTime {
    fn from(value: &SelfStatisticsTimePlan) -> Self {
        Self {
            time: value.selection.clone(),
            timezone: value.timezone.clone(),
            as_of_ms: value.as_of_ms,
            current: value.current,
            previous: value.previous,
            previous_unavailable: value.previous_unavailable,
            granularity: value.granularity,
            adjustments: value.adjustments,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Metadata {
    pub timezone: String,
    pub as_of_ms: i64,
    pub range: StatisticsRange,
    pub query_complete: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct TotalTokenValue {
    #[serde(flatten)]
    pub value: TokenValue,
    pub partial_samples: String,
}
fn total_tokens(value: cyder_domain::statistics::KnownQuantity, partial: u64) -> TotalTokenValue {
    TotalTokenValue {
        value: value.into(),
        partial_samples: partial.to_string(),
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct CoreSummary {
    pub request_count: String,
    pub success_count: String,
    pub total_tokens: TotalTokenValue,
    pub wallet: Wallet,
}

#[derive(Debug, Serialize)]
pub(crate) struct Today {
    #[serde(flatten)]
    pub metadata: Metadata,
    pub summary: CoreSummary,
    pub input_tokens: TokenValue,
    pub output_tokens: TokenValue,
}

#[derive(Debug, Serialize)]
pub(crate) struct Lifetime {
    #[serde(flatten)]
    pub metadata: Metadata,
    pub request_count: String,
    pub total_tokens: TotalTokenValue,
    pub input_tokens: TokenValue,
    pub output_tokens: TokenValue,
    pub cache_ratio: CacheRatio,
    pub wallet: Wallet,
}

#[derive(Debug, Serialize)]
pub(crate) struct Previous {
    #[serde(flatten)]
    pub metadata: Metadata,
    pub filters: SelfStatisticsFilterInput,
    pub summary: CoreSummary,
}

#[derive(Debug, Serialize)]
pub(crate) struct Counts {
    pub total: String,
    pub success: String,
    pub error: String,
    pub cancelled: String,
}
impl Counts {
    fn new(value: OperationsRequestCounts) -> Result<Self, SelfAccountError> {
        Ok(Self {
            total: value
                .total()
                .map_err(|_| SelfAccountError::Unavailable)?
                .to_string(),
            success: value.success.to_string(),
            error: value.error.to_string(),
            cancelled: value.cancelled.to_string(),
        })
    }
}
fn counts(value: PersonalTotalsV22) -> OperationsRequestCounts {
    OperationsRequestCounts {
        success: value.requests.success_count,
        error: value.requests.error_count,
        cancelled: value.requests.cancelled_count,
    }
}

fn core(
    requests: OperationsRequestCounts,
    usage: RequestUsageTotalsV22,
    wallet: SelfStatisticsWalletTotals,
    partial: u64,
) -> Result<CoreSummary, SelfAccountError> {
    let total = requests
        .total()
        .map_err(|_| SelfAccountError::Unavailable)?;
    Ok(CoreSummary {
        request_count: total.to_string(),
        success_count: requests.success.to_string(),
        total_tokens: total_tokens(usage.known_token_lower_bound, partial),
        wallet: Wallet::from_domain(wallet, total)?,
    })
}
fn cache(value: cyder_domain::statistics::CacheRatio) -> CacheRatio {
    CacheRatio {
        read_tokens: value.read_tokens.to_string(),
        total_input_tokens: value.total_input_tokens.to_string(),
        valid_samples: value.valid_components.to_string(),
    }
}
fn ratio(value: QualityRatio) -> Ratio {
    Ratio {
        numerator: value.numerator.to_string(),
        denominator: value.denominator.to_string(),
    }
}
fn metadata(value: &FactPersonalSummary, timezone: StatisticsTimezone, as_of_ms: i64) -> Metadata {
    Metadata {
        timezone: timezone.name().into(),
        as_of_ms,
        range: value.range,
        query_complete: value.query_complete,
    }
}

pub(super) fn today(
    value: FactPersonalSummary,
    timezone: StatisticsTimezone,
    as_of_ms: i64,
) -> Result<Today, SelfAccountError> {
    Ok(Today {
        metadata: metadata(&value, timezone, as_of_ms),
        summary: core(
            value.requests,
            value.usage,
            value.wallet,
            value.token_partial_requests,
        )?,
        input_tokens: value.usage.input_tokens.into(),
        output_tokens: value.usage.output_tokens.into(),
    })
}
pub(super) fn lifetime(
    value: FactPersonalSummary,
    timezone: StatisticsTimezone,
    as_of_ms: i64,
) -> Result<Lifetime, SelfAccountError> {
    let total = value
        .requests
        .total()
        .map_err(|_| SelfAccountError::Unavailable)?;
    Ok(Lifetime {
        metadata: metadata(&value, timezone, as_of_ms),
        request_count: total.to_string(),
        total_tokens: total_tokens(
            value.usage.known_token_lower_bound,
            value.token_partial_requests,
        ),
        input_tokens: value.usage.input_tokens.into(),
        output_tokens: value.usage.output_tokens.into(),
        cache_ratio: cache(value.usage.cache_ratio),
        wallet: Wallet::from_domain(value.wallet, total)?,
    })
}
pub(super) fn previous(
    plan: ReadPlan,
    value: FactPersonalSummary,
) -> Result<Previous, SelfAccountError> {
    Ok(Previous {
        metadata: Metadata {
            timezone: plan.time.timezone,
            as_of_ms: plan.time.as_of_ms,
            range: value.range,
            query_complete: value.query_complete,
        },
        filters: plan.filters,
        summary: core(
            value.requests,
            value.usage,
            value.wallet,
            value.token_partial_requests,
        )?,
    })
}

#[derive(Debug, Serialize)]
pub(crate) struct DetailedTokens {
    pub input: TokenValue,
    pub output: TokenValue,
    pub uncached_input: TokenValue,
    pub cache_read_input: TokenValue,
    pub cache_write_input: TokenValue,
    pub cache_ratio: CacheRatio,
}
#[derive(Debug, Serialize)]
pub(crate) struct Performance {
    pub average_ttft_ms: Option<Ratio>,
    pub average_duration_ms: Option<Ratio>,
    pub ttft_samples: String,
    pub duration_samples: String,
    pub generation_output_rate: OutputRate,
    pub end_to_end_output_rate: OutputRate,
}
#[derive(Debug, Serialize)]
pub(crate) struct TrendPoint {
    #[serde(flatten)]
    pub bucket: StatisticsBucket,
    pub requests: Counts,
    pub input_tokens: TokenValue,
    pub output_tokens: TokenValue,
    pub wallet: Wallet,
}
#[derive(Debug, Serialize)]
pub(crate) struct Current {
    #[serde(flatten)]
    pub metadata: Metadata,
    pub granularity: StatisticsGranularity,
    pub filters: SelfStatisticsFilterInput,
    pub summary: CoreSummary,
    pub requests: Counts,
    pub tokens: DetailedTokens,
    pub performance: Performance,
    pub trend: Vec<TrendPoint>,
}

pub(super) fn current(
    plan: ReadPlan,
    value: FactPersonalCurrent,
) -> Result<Current, SelfAccountError> {
    if plan.time.current_buckets.len() != value.trend.len() {
        return Err(SelfAccountError::Unavailable);
    }
    let totals = value.totals;
    let q = value.quality;
    let trend = plan
        .time
        .current_buckets
        .into_iter()
        .zip(value.trend)
        .map(|(bucket, totals)| {
            let requests = counts(totals);
            Ok(TrendPoint {
                bucket,
                requests: Counts::new(requests)?,
                input_tokens: totals.usage.input_tokens.into(),
                output_tokens: totals.usage.output_tokens.into(),
                wallet: Wallet::from_domain(
                    totals.wallet,
                    requests
                        .total()
                        .map_err(|_| SelfAccountError::Unavailable)?,
                )?,
            })
        })
        .collect::<Result<_, SelfAccountError>>()?;
    Ok(Current {
        metadata: Metadata {
            timezone: plan.time.timezone,
            as_of_ms: plan.time.as_of_ms,
            range: value.range,
            query_complete: value.query_complete,
        },
        granularity: plan.time.granularity,
        filters: plan.filters,
        summary: core(
            counts(totals),
            totals.usage,
            totals.wallet,
            totals.token_partial_requests,
        )?,
        requests: Counts::new(counts(totals))?,
        tokens: DetailedTokens {
            input: totals.usage.input_tokens.into(),
            output: totals.usage.output_tokens.into(),
            uncached_input: totals.tokens.uncached_input.into(),
            cache_read_input: totals.tokens.cache_read_input.into(),
            cache_write_input: totals.tokens.cache_write_input.into(),
            cache_ratio: cache(totals.usage.cache_ratio),
        },
        performance: Performance {
            average_ttft_ms: q.ttft.histogram.mean_ms().map(ratio),
            average_duration_ms: q.total_duration.histogram.mean_ms().map(ratio),
            ttft_samples: q.ttft.histogram.snapshot().count.to_string(),
            duration_samples: q.total_duration.histogram.snapshot().count.to_string(),
            generation_output_rate: OutputRate::from_domain(q.output_rate)?,
            end_to_end_output_rate: OutputRate::from_domain(q.end_to_end_output_rate)?,
        },
        trend,
    })
}

#[derive(Debug, Serialize)]
pub(crate) struct ModelRow {
    #[serde(flatten)]
    pub identity: GroupIdentity,
    pub name: Option<String>,
    pub requests: Counts,
    pub total_tokens: TotalTokenValue,
    pub wallet: Wallet,
}
#[derive(Debug, Serialize)]
pub(crate) struct ModelPage {
    pub items: Vec<ModelRow>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}
#[derive(Debug, Serialize)]
pub(crate) struct Models {
    #[serde(flatten)]
    pub metadata: Metadata,
    pub filters: SelfStatisticsFilterInput,
    pub grouping: SelfStatisticsGrouping,
    pub order: SelfStatisticsModelOrder,
    pub models: ModelPage,
}
pub(super) fn models(
    plan: ReadPlan,
    grouping: SelfStatisticsGrouping,
    order: SelfStatisticsModelOrder,
    value: FactPersonalModels,
) -> Result<Models, SelfAccountError> {
    let page = value.models;
    let items = page
        .items
        .into_iter()
        .map(|row| {
            use cyder_domain::statistics::self_statistics::SelfStatisticsGroup::*;
            let identity = match row.group {
                Physical(id) => GroupIdentity::Physical { id: id.to_string() },
                Logical(id) => GroupIdentity::Logical { id: id.to_string() },
                PhysicalDirect => GroupIdentity::PhysicalDirect,
                Unknown => GroupIdentity::Unknown,
            };
            let requests = counts(row.totals);
            Ok(ModelRow {
                identity,
                name: row.name,
                requests: Counts::new(requests)?,
                total_tokens: total_tokens(
                    row.totals.usage.known_token_lower_bound,
                    row.totals.token_partial_requests,
                ),
                wallet: Wallet::from_domain(
                    row.totals.wallet,
                    requests
                        .total()
                        .map_err(|_| SelfAccountError::Unavailable)?,
                )?,
            })
        })
        .collect::<Result<_, SelfAccountError>>()?;
    Ok(Models {
        metadata: Metadata {
            timezone: plan.time.timezone,
            as_of_ms: plan.time.as_of_ms,
            range: plan.time.current,
            query_complete: value.query_complete,
        },
        filters: plan.filters,
        grouping,
        order,
        models: ModelPage {
            items,
            total: page.total,
            limit: page.page.limit,
            offset: page.page.offset,
        },
    })
}
