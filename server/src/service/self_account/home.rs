//! Minimal browser home projections. Resource counts use the same published
//! visibility snapshot as the self model directory.

use std::collections::BTreeSet;

use cyder_database::{
    statistics::StatisticsRepository,
    user::{UserKeyRepository, UserKeySummary, UserRepository},
    user_key_policy::UserKeyPolicyRepository,
};
use cyder_domain::statistics::{
    StatisticsGranularity, StatisticsPreset, StatisticsTimezone,
    comparison::OperationsComparisonPlan,
    operations::*,
    quality::{OperationsQualityTotals, QualityRatio},
};
use serde::Serialize;

use super::{SelfAccountError, SelfAccountService, SelfSubject};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfOverview {
    pub balance_picos: String,
    pub currency: String,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub key_count: i64,
    pub max_keys_per_user: i32,
    pub visible_provider_count: usize,
    pub visible_model_count: usize,
    pub browser_origin: Option<String>,
    pub key_status: UserKeySummary,
    pub credit_plan: Option<super::credit::SelfCreditPlan>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfHomeStatistics {
    pub timezone: String,
    pub snapshot_ms: i64,
    pub today_start_ms: i64,
    pub today_end_ms: i64,
    pub granularity: StatisticsGranularity,
    pub query_complete: bool,
    pub lifetime: SelfHomeTotals,
    pub today: SelfHomeTotals,
    pub previous: Option<SelfHomeTotals>,
    pub previous_range: Option<cyder_domain::statistics::StatisticsRange>,
    pub comparison_adjusted: bool,
    pub performance: SelfHomePerformance,
    pub trend: Vec<SelfHomePoint>,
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
    pub wallet_debit_complete: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfHomePerformance {
    pub average_ttft_ms: Option<String>,
    pub average_duration_ms: Option<String>,
    pub output_tokens_per_second: Option<String>,
    pub ttft_samples: u64,
    pub duration_samples: u64,
    pub output_rate_samples: u64,
}

fn ratio_text(value: Option<QualityRatio>) -> Result<Option<String>, SelfAccountError> {
    value
        .map(|ratio| {
            let scaled = ratio
                .numerator
                .checked_mul(100)
                .and_then(|v| v.checked_add(ratio.denominator / 2))
                .and_then(|v| v.checked_div(ratio.denominator))
                .ok_or(SelfAccountError::Unavailable)?;
            Ok(format!("{}.{:02}", scaled / 100, scaled % 100))
        })
        .transpose()
}
impl SelfHomePerformance {
    fn from_domain(value: OperationsQualityTotals) -> Result<Self, SelfAccountError> {
        Ok(Self {
            average_ttft_ms: ratio_text(value.ttft.histogram.mean_ms())?,
            average_duration_ms: ratio_text(value.total_duration.histogram.mean_ms())?,
            output_tokens_per_second: ratio_text(
                value
                    .output_rate
                    .tokens_per_second()
                    .map_err(|_| SelfAccountError::Unavailable)?,
            )?,
            ttft_samples: value.ttft.histogram.snapshot().count,
            duration_samples: value.total_duration.histogram.snapshot().count,
            output_rate_samples: value.output_rate.valid_samples,
        })
    }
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
        let keys = UserKeyRepository::summary_for_user(
            &self.database,
            subject.user_id(),
            chrono::Utc::now().timestamp_millis(),
        )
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
        let credit = self.credit_summary(subject).await?;
        let admission = account.admission_policy.governance();
        Ok(SelfOverview {
            balance_picos: credit.balance_picos,
            currency: credit.currency.as_str().to_owned(),
            rate_limit_rpm: admission.rate_limit_rpm(),
            max_concurrent_requests: admission.max_concurrent_requests(),
            key_count: keys.total,
            max_keys_per_user: policy.max_keys_per_user(),
            visible_provider_count: providers.len(),
            visible_model_count: models.len(),
            browser_origin: browser_origin.map(str::to_owned),
            key_status: keys,
            credit_plan: credit.plan,
        })
    }

    pub(crate) async fn home_statistics(
        &self,
        subject: &SelfSubject,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<SelfHomeStatistics, SelfAccountError> {
        let comparison = OperationsComparisonPlan::for_preset(
            StatisticsPreset::Today,
            timezone,
            snapshot_ms,
            OperationsSelection {
                view: OperationsView::Request,
                grouping: OperationsGrouping::Physical,
                money_metric: OperationsMoneyMetric::WalletDebit,
                filters: OperationsFilters {
                    user_id: Some(subject.user_id()),
                    ..Default::default()
                },
            },
        )
        .map_err(|_| SelfAccountError::Unavailable)?;
        let range = comparison.current;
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
        let snapshot = StatisticsRepository::personal_facts_home(
            &self.database,
            subject.user_id(),
            range.start_ms,
            range.end_ms,
            buckets,
            comparison.previous,
        )
        .await
        .map_err(|_| SelfAccountError::Unavailable)?;
        Ok(SelfHomeStatistics {
            timezone: timezone.name().to_owned(),
            snapshot_ms,
            today_start_ms: range.start_ms,
            today_end_ms: range.end_ms,
            granularity: StatisticsGranularity::FiveMinute,
            query_complete: snapshot.query_complete,
            lifetime: SelfHomeTotals::from_db(snapshot.lifetime)?,
            today: SelfHomeTotals::from_db(snapshot.today)?,
            previous: snapshot.previous.map(SelfHomeTotals::from_db).transpose()?,
            previous_range: comparison.previous,
            comparison_adjusted: comparison.adjustments != Default::default(),
            performance: SelfHomePerformance::from_domain(snapshot.quality)?,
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
        value: cyder_domain::statistics::v22::PersonalTotalsV22,
    ) -> Result<Self, SelfAccountError> {
        let input_unknown = value.usage.input_tokens.unknown_samples;
        let request_count = value
            .requests
            .total_count()
            .map_err(|_| SelfAccountError::Unavailable)?;
        let has_input_evidence = value.usage.input_tokens.known_samples > 0 || input_unknown > 0;
        let has_output_evidence = value.usage.output_tokens.known_samples > 0
            || value.usage.output_tokens.unknown_samples > 0;
        let has_wallet_known = value.wallet.known_requests > 0;
        Ok(Self {
            request_count,
            success_count: value.requests.success_count,
            error_count: value.requests.error_count,
            cancelled_count: value.requests.cancelled_count,
            input_tokens_known: (request_count == 0 || has_input_evidence)
                .then(|| value.usage.input_tokens.known_sum.to_string()),
            input_tokens_unknown_samples: input_unknown,
            output_tokens_known: (request_count == 0 || has_output_evidence)
                .then(|| value.usage.output_tokens.known_sum.to_string()),
            output_tokens_unknown_samples: value.usage.output_tokens.unknown_samples,
            wallet_currency: value
                .wallet
                .currency
                .ok_or(SelfAccountError::Unavailable)?
                .as_str()
                .into(),
            wallet_debit_known: (request_count == 0 || has_wallet_known)
                .then(|| format_picos_i128(value.wallet.known_debit_picos)),
            wallet_debit_state: if request_count == 0 {
                "NO_REQUESTS"
            } else if has_wallet_known {
                "KNOWN_LOWER_BOUND"
            } else {
                "UNKNOWN"
            },
            wallet_debit_complete: value.wallet.known_requests == request_count
                && value.wallet.unknown_requests == 0
                && value.wallet.pending_requests == 0
                && value.wallet.partial_requests == 0,
            wallet_debit_unknown_count: value
                .wallet
                .unknown_requests
                .checked_add(value.wallet.pending_requests)
                .ok_or(SelfAccountError::Unavailable)?,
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

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::statistics::quality::{QualityOutputRate, QualitySample};

    #[test]
    fn home_performance_uses_valid_sample_means_and_weighted_generation_rate() {
        let mut quality = OperationsQualityTotals::default();
        quality.ttft.add(QualitySample::Valid(10)).unwrap();
        quality.ttft.add(QualitySample::Valid(30)).unwrap();
        quality.ttft.add(QualitySample::Missing).unwrap();
        quality
            .total_duration
            .add(QualitySample::Valid(201))
            .unwrap();
        quality.output_rate = QualityOutputRate {
            output_tokens: 29,
            interval_ms: 150,
            valid_samples: 1,
            ..Default::default()
        };
        let value = SelfHomePerformance::from_domain(quality).unwrap();
        assert_eq!(value.average_ttft_ms.as_deref(), Some("20.00"));
        assert_eq!(value.average_duration_ms.as_deref(), Some("201.00"));
        assert_eq!(value.output_tokens_per_second.as_deref(), Some("193.33"));
        assert_eq!(value.ttft_samples, 2);
        let empty = SelfHomePerformance::from_domain(Default::default()).unwrap();
        assert!(
            empty.average_ttft_ms.is_none()
                && empty.average_duration_ms.is_none()
                && empty.output_tokens_per_second.is_none()
        );
    }
}
