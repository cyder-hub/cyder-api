use super::*;
use cyder_database::statistics::{
    StatisticsSelfGroupsPage, StatisticsSelfHistoryOptionsPage, StatisticsSelfUsageSnapshot,
};
use cyder_domain::statistics::{
    KnownQuantity,
    self_statistics::{SelfStatisticsGroup, SelfStatisticsTotals},
};

#[derive(Debug, Serialize)]
pub(crate) struct SelfStatisticsUsage {
    pub preset: SelfStatisticsPreset,
    pub timezone: String,
    pub as_of_ms: i64,
    pub range: StatisticsRange,
    pub granularity: StatisticsGranularity,
    pub filters: SelfStatisticsFilterInput,
    pub projection: Projection,
    pub snapshot_revision: String,
    pub totals: Totals,
    pub trend: Vec<Point>,
    pub physical: GroupsPage,
    pub logical: GroupsPage,
}

#[derive(Debug, Serialize)]
pub(crate) struct Projection {
    pub mode: &'static str,
    pub coverage_complete: bool,
    /// These queues are constrained to the subject's selected range/filters.
    pub pending_count: i64,
    pub awaiting_usd_count: i64,
    pub data_updated_at: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct RequestCounts {
    pub total: u64,
    pub success: u64,
    pub failed: u64,
    pub error: u64,
    pub cancelled: u64,
}

#[derive(Debug, Serialize)]
pub(crate) struct TokenValue {
    pub known_sum: String,
    pub known_samples: u64,
    pub unknown_samples: u64,
}

impl From<KnownQuantity> for TokenValue {
    fn from(value: KnownQuantity) -> Self {
        Self {
            known_sum: value.known_sum.to_string(),
            known_samples: value.known_samples,
            unknown_samples: value.unknown_samples,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct CacheRatio {
    pub read_tokens: String,
    pub total_input_tokens: String,
    pub valid_components: u64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Tokens {
    pub input: TokenValue,
    pub uncached_input: TokenValue,
    pub cache_write_input: TokenValue,
    pub cache_read_input: TokenValue,
    pub output: TokenValue,
    pub cache_ratio: CacheRatio,
}

#[derive(Debug, Serialize)]
pub(crate) struct Wallet {
    pub currency: String,
    pub known_debit_picos: String,
    pub known_debit: String,
    pub complete_debit_picos: Option<String>,
    pub state: &'static str,
    pub known_requests: u64,
    pub unknown_requests: u64,
    pub pending_requests: u64,
    pub partial_requests: u64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Totals {
    pub requests: RequestCounts,
    pub tokens: Tokens,
    pub wallet: Wallet,
}

impl Totals {
    fn from_domain(
        value: SelfStatisticsTotals,
        coverage_complete: bool,
    ) -> Result<Self, SelfAccountError> {
        let total = value
            .requests
            .total_count()
            .map_err(|_| SelfAccountError::Unavailable)?;
        let failed = value
            .requests
            .error_count
            .checked_add(value.requests.cancelled_count)
            .ok_or(SelfAccountError::Unavailable)?;
        let currency = value.wallet.currency.ok_or(SelfAccountError::Unavailable)?;
        let state = if !coverage_complete {
            "INCOMPLETE"
        } else if total == 0 {
            "NO_REQUESTS"
        } else if value.wallet.known_requests == 0 {
            "UNKNOWN"
        } else if value.wallet.unknown_requests > 0 || value.wallet.partial_requests > 0 {
            "PARTIAL"
        } else {
            "KNOWN"
        };
        let mut input = value.tokens.uncached_input;
        input
            .merge(value.tokens.cache_write_input)
            .map_err(|_| SelfAccountError::Unavailable)?;
        input
            .merge(value.tokens.cache_read_input)
            .map_err(|_| SelfAccountError::Unavailable)?;
        Ok(Self {
            requests: RequestCounts {
                total,
                success: value.requests.success_count,
                failed,
                error: value.requests.error_count,
                cancelled: value.requests.cancelled_count,
            },
            tokens: Tokens {
                input: input.into(),
                uncached_input: value.tokens.uncached_input.into(),
                cache_write_input: value.tokens.cache_write_input.into(),
                cache_read_input: value.tokens.cache_read_input.into(),
                output: value.tokens.output.into(),
                cache_ratio: CacheRatio {
                    read_tokens: value.tokens.cache_ratio.read_tokens.to_string(),
                    total_input_tokens: value.tokens.cache_ratio.total_input_tokens.to_string(),
                    valid_components: value.tokens.cache_ratio.valid_components,
                },
            },
            wallet: Wallet {
                currency: currency.as_str().into(),
                known_debit_picos: value.wallet.known_debit_picos.to_string(),
                known_debit: super::super::home::format_picos_i128(value.wallet.known_debit_picos),
                complete_debit_picos: coverage_complete
                    .then(|| {
                        value
                            .wallet
                            .complete_debit_picos()
                            .map(|picos| picos.to_string())
                    })
                    .flatten(),
                state,
                known_requests: value.wallet.known_requests,
                unknown_requests: value.wallet.unknown_requests,
                pending_requests: value.wallet.pending_requests,
                partial_requests: value.wallet.partial_requests,
            },
        })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Point {
    #[serde(flatten)]
    pub bucket: StatisticsBucket,
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GroupIdentity {
    Physical { id: String },
    Logical { id: String },
    PhysicalDirect,
    Unknown,
}

#[derive(Debug, Serialize)]
pub(crate) struct Group {
    #[serde(flatten)]
    pub identity: GroupIdentity,
    pub name: Option<String>,
    pub totals: Totals,
}

#[derive(Debug, Serialize)]
pub(crate) struct GroupsPage {
    pub items: Vec<Group>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

fn group_page(
    page: StatisticsSelfGroupsPage,
    coverage_complete: bool,
) -> Result<GroupsPage, SelfAccountError> {
    let items = page
        .items
        .into_iter()
        .map(|row| {
            let identity = match row.group {
                SelfStatisticsGroup::Physical(id) => GroupIdentity::Physical { id: id.to_string() },
                SelfStatisticsGroup::Logical(id) => GroupIdentity::Logical { id: id.to_string() },
                SelfStatisticsGroup::PhysicalDirect => GroupIdentity::PhysicalDirect,
                SelfStatisticsGroup::Unknown => GroupIdentity::Unknown,
            };
            Ok(Group {
                identity,
                name: row.name,
                totals: Totals::from_domain(row.totals, coverage_complete)?,
            })
        })
        .collect::<Result<_, SelfAccountError>>()?;
    Ok(GroupsPage {
        items,
        total: page.total,
        limit: page.page.limit,
        offset: page.page.offset,
    })
}

pub(super) fn usage(
    plan: SelfStatisticsPlan,
    snapshot: StatisticsSelfUsageSnapshot,
) -> Result<SelfStatisticsUsage, SelfAccountError> {
    let complete = snapshot.coverage_complete;
    Ok(SelfStatisticsUsage {
        preset: plan.input.preset,
        timezone: plan.timezone.name().into(),
        as_of_ms: plan.as_of_ms,
        range: plan.range,
        granularity: plan.granularity,
        filters: plan.input.filters,
        projection: Projection {
            mode: snapshot.projection.mode(),
            coverage_complete: complete,
            pending_count: snapshot.projection.pending_count,
            awaiting_usd_count: snapshot.projection.awaiting_usd_count,
            data_updated_at: snapshot.projection.data_updated_at,
        },
        snapshot_revision: snapshot.snapshot_revision,
        totals: Totals::from_domain(snapshot.totals, complete)?,
        trend: plan
            .buckets
            .into_iter()
            .zip(snapshot.trend)
            .map(|(bucket, totals)| {
                Ok(Point {
                    bucket,
                    totals: Totals::from_domain(totals, complete)?,
                })
            })
            .collect::<Result<_, SelfAccountError>>()?,
        physical: group_page(snapshot.physical, complete)?,
        logical: group_page(snapshot.logical, complete)?,
    })
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum OptionIdentity {
    Physical { id: String },
    Logical { id: String },
    ApiKey { id: String },
    Operation { operation: RequestOperation },
}

#[derive(Debug, Serialize)]
pub(crate) struct HistoricalOption {
    #[serde(flatten)]
    pub identity: OptionIdentity,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct OptionsPage {
    pub items: Vec<HistoricalOption>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfStatisticsContext {
    pub preset: SelfStatisticsPreset,
    pub presets: [SelfStatisticsPreset; 6],
    pub timezone: String,
    pub as_of_ms: i64,
    pub range: StatisticsRange,
    pub kind: SelfStatisticsContextKind,
    pub max_points: usize,
    pub max_group_rows: usize,
    pub options: OptionsPage,
}

pub(super) fn context(
    plan: SelfStatisticsContextPlan,
    page: StatisticsSelfHistoryOptionsPage,
) -> SelfStatisticsContext {
    let items = page
        .items
        .into_iter()
        .map(|row| {
            let identity = match row.identity {
                StatisticsSelfOptionIdentity::Physical(id) => {
                    OptionIdentity::Physical { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::Logical(id) => {
                    OptionIdentity::Logical { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::ApiKey(id) => {
                    OptionIdentity::ApiKey { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::Operation(operation) => {
                    OptionIdentity::Operation { operation }
                }
            };
            HistoricalOption {
                identity,
                name: row.name,
            }
        })
        .collect();
    SelfStatisticsContext {
        preset: plan.input.preset,
        presets: SelfStatisticsPreset::ALL,
        timezone: plan.timezone.name().into(),
        as_of_ms: plan.as_of_ms,
        range: plan.range,
        kind: plan.input.kind,
        max_points: 1000,
        max_group_rows: 100,
        options: OptionsPage {
            items,
            total: page.total,
            limit: page.page.limit,
            offset: page.page.offset,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        credit::AccountCurrency, statistics::self_statistics::SelfStatisticsWalletTotals,
    };

    #[test]
    fn wide_money_and_tokens_stay_strings_and_building_never_claims_complete_zero() {
        let mut total = SelfStatisticsTotals {
            wallet: SelfStatisticsWalletTotals {
                currency: Some(AccountCurrency::Usd),
                ..Default::default()
            },
            ..Default::default()
        };
        let building = serde_json::to_value(Totals::from_domain(total, false).unwrap()).unwrap();
        assert_eq!(building["wallet"]["state"], "INCOMPLETE");
        assert!(building["wallet"]["complete_debit_picos"].is_null());
        total.requests.success_count = 1;
        total.wallet.known_requests = 1;
        let zero = serde_json::to_value(Totals::from_domain(total, true).unwrap()).unwrap();
        assert_eq!(zero["wallet"]["state"], "KNOWN");
        assert_eq!(zero["wallet"]["complete_debit_picos"], "0");
        total.wallet.known_debit_picos = 12_000_000_000_000_000_006;
        total.tokens.uncached_input.known_sum = 12_000_000_000_000_000_002;
        total.tokens.uncached_input.known_samples = 1;
        let wide = serde_json::to_value(Totals::from_domain(total, true).unwrap()).unwrap();
        assert_eq!(wide["tokens"]["input"]["known_sum"], "12000000000000000002");
        assert_eq!(wide["wallet"]["known_debit_picos"], "12000000000000000006");
        assert_eq!(wide["wallet"]["known_debit"], "12000000.000000000006");
        total.wallet.partial_requests = 1;
        let partial = serde_json::to_value(Totals::from_domain(total, true).unwrap()).unwrap();
        assert_eq!(partial["wallet"]["state"], "PARTIAL");
        assert!(partial["wallet"]["complete_debit_picos"].is_null());
        total.wallet.known_requests = 0;
        total.wallet.partial_requests = 0;
        total.wallet.unknown_requests = 1;
        total.wallet.known_debit_picos = 0;
        let unknown = serde_json::to_value(Totals::from_domain(total, true).unwrap()).unwrap();
        assert_eq!(unknown["wallet"]["state"], "UNKNOWN");
        assert!(unknown["wallet"]["complete_debit_picos"].is_null());
    }
}
