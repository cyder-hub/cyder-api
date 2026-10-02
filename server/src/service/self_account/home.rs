//! Minimal browser home projections. Resource counts use the same published
//! visibility snapshot as the self model directory.

use std::collections::BTreeSet;

use cyder_database::{
    statistics::StatisticsRepository,
    user::{UserKeyRepository, UserRepository},
    user_key_policy::UserKeyPolicyRepository,
};
use cyder_domain::{
    credit::format_picos_decimal,
    statistics::{StatisticsGranularity, StatisticsPreset, StatisticsRange, StatisticsTimezone},
};
use serde::Serialize;

use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfOverview {
    pub balance: String,
    pub currency: String,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub key_count: i64,
    pub max_keys_per_user: i32,
    pub visible_provider_count: usize,
    pub visible_model_count: usize,
    pub browser_origin: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfHomeStatistics {
    pub timezone: String,
    pub snapshot_ms: i64,
    pub today_start_ms: i64,
    pub today_end_ms: i64,
    pub granularity: StatisticsGranularity,
    pub projection: SelfProjectionFreshness,
    pub lifetime: SelfHomeTotals,
    pub today: SelfHomeTotals,
    pub trend: Vec<SelfHomePoint>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfProjectionFreshness {
    pub mode: &'static str,
    pub last_success_at: Option<i64>,
    pub data_updated_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfHomeTotals {
    pub request_count: u64,
    pub success_count: u64,
    pub error_count: u64,
    pub cancelled_count: u64,
    pub input_tokens_known: Option<String>,
    pub input_tokens_unknown_samples: u64,
    pub output_tokens_known: Option<String>,
    pub output_tokens_unknown_samples: u64,
    pub wallet_currency: String,
    pub wallet_debit_known: Option<String>,
    pub wallet_debit_state: &'static str,
    pub wallet_debit_unknown_count: u64,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfHomePoint {
    pub start_ms: i64,
    pub end_ms: i64,
    pub local_start: String,
    pub utc_offset_seconds: i32,
    pub totals: SelfHomeTotals,
}

impl SelfAccountService {
    pub(crate) async fn overview(
        &self,
        subject: &SelfSubject,
        browser_origin: Option<&str>,
    ) -> Result<SelfOverview, SelfAccountError> {
        let account = UserRepository::get(&self.database, subject.user_id())
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let keys = UserKeyRepository::list_for_user(&self.database, subject.user_id(), 1, 0)
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let policy = UserKeyPolicyRepository::get(&self.database)
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let (models, _) = self.visible_model_rows(subject).await?;
        let providers = models
            .iter()
            .map(|model| model.provider_id)
            .collect::<BTreeSet<_>>();
        let user = account.user.state();
        Ok(SelfOverview {
            balance: format_picos_decimal(account.available_amount_picos),
            currency: account.currency.as_str().to_owned(),
            rate_limit_rpm: user.rate_limit_rpm,
            max_concurrent_requests: user.max_concurrent_requests,
            key_count: keys.total,
            max_keys_per_user: policy.max_keys_per_user(),
            visible_provider_count: providers.len(),
            visible_model_count: models.len(),
            browser_origin: browser_origin.map(str::to_owned),
        })
    }

    pub(crate) async fn home_statistics(
        &self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<SelfHomeStatistics, SelfAccountError> {
        let range = StatisticsRange::from_preset(StatisticsPreset::Today, timezone, snapshot_ms)
            .map_err(|_| SelfAccountError::Unavailable)?;
        let display = crate::service::metrics::statistics::plan_display_buckets(
            range,
            timezone,
            StatisticsGranularity::FiveMinute,
        )
        .map_err(|_| SelfAccountError::Unavailable)?;
        let buckets = display
            .iter()
            .map(|bucket| cyder_database::statistics::StatisticsBucketRange {
                start_ms: bucket.start_ms,
                end_ms: bucket.end_ms,
            })
            .collect();
        let account = UserRepository::get(&self.database, subject.user_id())
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let snapshot = StatisticsRepository::self_home(
            &self.database,
            subject.user_id(),
            account.currency.as_str(),
            range.start_ms,
            range.end_ms,
            buckets,
        )
        .await
        .map_err(|_| SelfAccountError::Unavailable)?;
        Ok(SelfHomeStatistics {
            timezone: timezone.name().to_owned(),
            snapshot_ms,
            today_start_ms: range.start_ms,
            today_end_ms: range.end_ms,
            granularity: StatisticsGranularity::FiveMinute,
            projection: SelfProjectionFreshness {
                mode: snapshot.projection.mode(),
                last_success_at: snapshot.projection.last_success_at,
                data_updated_at: snapshot.projection.data_updated_at,
            },
            lifetime: SelfHomeTotals::from_db(snapshot.lifetime)?,
            today: SelfHomeTotals::from_db(snapshot.today)?,
            trend: display
                .into_iter()
                .zip(snapshot.trend)
                .map(|(bucket, totals)| {
                    Ok(SelfHomePoint {
                        start_ms: bucket.start_ms,
                        end_ms: bucket.end_ms,
                        local_start: bucket.local_start,
                        utc_offset_seconds: bucket.utc_offset_seconds,
                        totals: SelfHomeTotals::from_db(totals)?,
                    })
                })
                .collect::<Result<Vec<_>, SelfAccountError>>()?,
        })
    }
}

impl SelfHomeTotals {
    fn from_db(
        value: cyder_database::statistics::StatisticsSelfTotals,
    ) -> Result<Self, SelfAccountError> {
        let input_unknown = value
            .usage
            .uncached_input
            .unknown_samples
            .checked_add(value.usage.cache_write_input.unknown_samples)
            .and_then(|count| count.checked_add(value.usage.cache_read_input.unknown_samples))
            .ok_or(SelfAccountError::Unavailable)?;
        let request_count = value
            .requests
            .total_count()
            .map_err(|_| SelfAccountError::Unavailable)?;
        let has_input_evidence = value.usage.uncached_input.known_samples > 0
            || value.usage.cache_write_input.known_samples > 0
            || value.usage.cache_read_input.known_samples > 0
            || input_unknown > 0;
        let has_output_evidence =
            value.usage.output.known_samples > 0 || value.usage.output.unknown_samples > 0;
        let has_wallet_known = value.wallet.source_known_count > 0;
        Ok(Self {
            request_count,
            success_count: value.requests.success_count,
            error_count: value.requests.error_count,
            cancelled_count: value.requests.cancelled_count,
            input_tokens_known: (request_count == 0 || has_input_evidence)
                .then(|| {
                    value
                        .usage
                        .input_known_lower_bound()
                        .map(|amount| amount.to_string())
                })
                .transpose()
                .map_err(|_| SelfAccountError::Unavailable)?,
            input_tokens_unknown_samples: input_unknown,
            output_tokens_known: (request_count == 0 || has_output_evidence)
                .then(|| value.usage.output.known_sum.to_string()),
            output_tokens_unknown_samples: value.usage.output.unknown_samples,
            wallet_currency: value.wallet_currency,
            wallet_debit_known: (request_count == 0 || has_wallet_known)
                .then(|| format_picos_i128(value.wallet.source_known_picos)),
            wallet_debit_state: if request_count == 0 {
                "NO_REQUESTS"
            } else if has_wallet_known {
                "KNOWN_LOWER_BOUND"
            } else {
                "UNKNOWN"
            },
            wallet_debit_unknown_count: value.wallet.unknown_amount_count,
        })
    }
}

pub(super) fn format_picos_i128(value: i128) -> String {
    let negative = value < 0;
    let magnitude = value.unsigned_abs();
    let whole = magnitude / 1_000_000_000_000;
    let fraction = magnitude % 1_000_000_000_000;
    if fraction == 0 {
        return format!("{}{whole}", if negative { "-" } else { "" });
    }
    format!(
        "{}{}.{:012}",
        if negative { "-" } else { "" },
        whole,
        fraction
    )
    .trim_end_matches('0')
    .to_owned()
}
