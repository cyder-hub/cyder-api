use chrono::{Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApiKeyQuotaWindowKind {
    Day,
    Month,
}

impl ApiKeyQuotaWindowKind {
    pub const ALL: [Self; 2] = [Self::Day, Self::Month];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "DAY",
            Self::Month => "MONTH",
        }
    }

    pub fn window_start(self, timestamp_ms: i64) -> Result<i64, ApiKeyQuotaRollupError> {
        match self {
            Self::Day => Ok(day_bucket_start(timestamp_ms)),
            Self::Month => checked_month_bucket_start(timestamp_ms),
        }
    }

    pub fn next_window_start(self, timestamp_ms: i64) -> Result<i64, ApiKeyQuotaRollupError> {
        let start = self.window_start(timestamp_ms)?;
        match self {
            Self::Day => start
                .checked_add(86_400_000)
                .ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms)),
            Self::Month => {
                let timestamp = Utc
                    .timestamp_millis_opt(start)
                    .single()
                    .ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms))?;
                let (year, month) = if timestamp.month() == 12 {
                    (timestamp.year().checked_add(1), 1)
                } else {
                    (Some(timestamp.year()), timestamp.month() + 1)
                };
                let year = year.ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms))?;
                Utc.with_ymd_and_hms(year, month, 1, 0, 0, 0)
                    .single()
                    .map(|value| value.timestamp_millis())
                    .ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms))
            }
        }
    }
}

impl TryFrom<&str> for ApiKeyQuotaWindowKind {
    type Error = ApiKeyQuotaRollupError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "DAY" => Ok(Self::Day),
            "MONTH" => Ok(Self::Month),
            _ => Err(ApiKeyQuotaRollupError::UnknownWindowKind(value.to_string())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyQuotaRollup {
    pub api_key_id: i64,
    pub window_kind: ApiKeyQuotaWindowKind,
    pub window_start: i64,
    pub request_count: i64,
    pub known_token_lower_bound: i64,
    pub token_usage_gap_count: i64,
}

impl ApiKeyQuotaRollup {
    pub fn try_new(
        api_key_id: i64,
        window_kind: ApiKeyQuotaWindowKind,
        window_start: i64,
        request_count: i64,
        known_token_lower_bound: i64,
        token_usage_gap_count: i64,
    ) -> Result<Self, ApiKeyQuotaRollupError> {
        if api_key_id <= 0 {
            return Err(ApiKeyQuotaRollupError::InvalidApiKeyId(api_key_id));
        }
        if request_count < 0 || known_token_lower_bound < 0 || token_usage_gap_count < 0 {
            return Err(ApiKeyQuotaRollupError::NegativeCounter);
        }
        if window_kind.window_start(window_start)? != window_start {
            return Err(ApiKeyQuotaRollupError::MisalignedWindow {
                kind: window_kind,
                start: window_start,
            });
        }
        Ok(Self {
            api_key_id,
            window_kind,
            window_start,
            request_count,
            known_token_lower_bound,
            token_usage_gap_count,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ApiKeyQuotaRollupError {
    #[error("API key id {0} is invalid")]
    InvalidApiKeyId(i64),
    #[error("quota rollup contains a negative counter")]
    NegativeCounter,
    #[error("quota window timestamp {0} is outside the supported UTC range")]
    TimestampOutOfRange(i64),
    #[error("quota window {kind:?} start {start} is not UTC aligned")]
    MisalignedWindow {
        kind: ApiKeyQuotaWindowKind,
        start: i64,
    },
    #[error("unknown quota window kind {0}")]
    UnknownWindowKind(String),
    #[error("quota rollup belongs to API key {actual}, expected {expected}")]
    ApiKeyMismatch { expected: i64, actual: i64 },
    #[error("quota rollup is outside the requested current window")]
    UnexpectedWindow,
    #[error("quota rollup contains a duplicate current window")]
    DuplicateWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyGovernanceSnapshot {
    pub api_key_id: i64,
    pub current_concurrency: u32,
    pub current_minute_bucket: Option<i64>,
    pub current_minute_request_count: u32,
    pub day_bucket: Option<i64>,
    pub daily_request_count: i64,
    pub daily_known_token_lower_bound: i64,
    pub daily_token_usage_gap_count: i64,
    pub month_bucket: Option<i64>,
    pub monthly_known_token_lower_bound: i64,
    pub monthly_token_usage_gap_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiKeyGovernanceAdmissionError {
    Internal(String),
    RateLimited {
        limit: i32,
        current: u32,
        retry_after: Duration,
    },
    ConcurrencyLimited {
        limit: i32,
        current: u32,
    },
    DailyRequestQuotaExceeded {
        limit: i64,
        current: i64,
        retry_after: Duration,
    },
    DailyTokenQuotaExceeded {
        limit: i64,
        current: i64,
        retry_after: Duration,
    },
    MonthlyTokenQuotaExceeded {
        limit: i64,
        current: i64,
        retry_after: Duration,
    },
}

impl ApiKeyGovernanceAdmissionError {
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after, .. }
            | Self::DailyRequestQuotaExceeded { retry_after, .. }
            | Self::DailyTokenQuotaExceeded { retry_after, .. }
            | Self::MonthlyTokenQuotaExceeded { retry_after, .. } => Some(*retry_after),
            Self::Internal(_) | Self::ConcurrencyLimited { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiKeyGovernancePolicy {
    pub api_key_id: i64,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub quota_daily_requests: Option<i64>,
    pub quota_daily_tokens: Option<i64>,
    pub quota_monthly_tokens: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct ApiKeyRuntimeState {
    pub(crate) current_concurrency: u32,
    pub(crate) active_request_leases: HashMap<String, ApiKeyActiveRequestLease>,
    pub(crate) current_minute_bucket: Option<i64>,
    pub(crate) current_minute_request_count: u32,
    pub(crate) day_bucket: Option<i64>,
    pub(crate) daily_request_count: i64,
    pub(crate) daily_known_token_lower_bound: i64,
    pub(crate) daily_token_usage_gap_count: i64,
    pub(crate) month_bucket: Option<i64>,
    pub(crate) monthly_known_token_lower_bound: i64,
    pub(crate) monthly_token_usage_gap_count: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct ApiKeyActiveRequestLease {
    pub(crate) expires_at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiKeyRollupBaseline {
    pub day_bucket: i64,
    pub daily_request_count: i64,
    pub daily_known_token_lower_bound: i64,
    pub daily_token_usage_gap_count: i64,
    pub month_bucket: i64,
    pub monthly_known_token_lower_bound: i64,
    pub monthly_token_usage_gap_count: i64,
}

impl ApiKeyRollupBaseline {
    pub fn for_timestamp(timestamp_ms: i64) -> Result<Self, ApiKeyQuotaRollupError> {
        Ok(Self {
            day_bucket: ApiKeyQuotaWindowKind::Day.window_start(timestamp_ms)?,
            month_bucket: ApiKeyQuotaWindowKind::Month.window_start(timestamp_ms)?,
            ..Self::default()
        })
    }

    pub fn from_rollups<'a>(
        api_key_id: i64,
        timestamp_ms: i64,
        rollups: impl IntoIterator<Item = &'a ApiKeyQuotaRollup>,
    ) -> Result<Self, ApiKeyQuotaRollupError> {
        if api_key_id <= 0 {
            return Err(ApiKeyQuotaRollupError::InvalidApiKeyId(api_key_id));
        }
        let mut baseline = Self::for_timestamp(timestamp_ms)?;
        let mut day_seen = false;
        let mut month_seen = false;
        for rollup in rollups {
            if rollup.api_key_id != api_key_id {
                return Err(ApiKeyQuotaRollupError::ApiKeyMismatch {
                    expected: api_key_id,
                    actual: rollup.api_key_id,
                });
            }
            match rollup.window_kind {
                ApiKeyQuotaWindowKind::Day if rollup.window_start == baseline.day_bucket => {
                    if day_seen {
                        return Err(ApiKeyQuotaRollupError::DuplicateWindow);
                    }
                    day_seen = true;
                    baseline.daily_request_count = rollup.request_count;
                    baseline.daily_known_token_lower_bound = rollup.known_token_lower_bound;
                    baseline.daily_token_usage_gap_count = rollup.token_usage_gap_count;
                }
                ApiKeyQuotaWindowKind::Month if rollup.window_start == baseline.month_bucket => {
                    if month_seen {
                        return Err(ApiKeyQuotaRollupError::DuplicateWindow);
                    }
                    month_seen = true;
                    baseline.monthly_known_token_lower_bound = rollup.known_token_lower_bound;
                    baseline.monthly_token_usage_gap_count = rollup.token_usage_gap_count;
                }
                _ => return Err(ApiKeyQuotaRollupError::UnexpectedWindow),
            }
        }
        Ok(baseline)
    }
}

impl ApiKeyRuntimeState {
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_current_minute_for_test(&mut self, bucket: i64, request_count: u32) {
        self.current_minute_bucket = Some(bucket);
        self.current_minute_request_count = request_count;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_daily_request_count_for_test(&mut self, request_count: i64) {
        self.daily_request_count = request_count;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_daily_known_token_lower_bound_for_test(&mut self, tokens: i64) {
        self.daily_known_token_lower_bound = tokens;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_monthly_known_token_lower_bound_for_test(&mut self, tokens: i64) {
        self.monthly_known_token_lower_bound = tokens;
    }

    pub fn snapshot(&self, api_key_id: i64) -> ApiKeyGovernanceSnapshot {
        ApiKeyGovernanceSnapshot {
            api_key_id,
            current_concurrency: self.current_concurrency,
            current_minute_bucket: self.current_minute_bucket,
            current_minute_request_count: self.current_minute_request_count,
            day_bucket: self.day_bucket,
            daily_request_count: self.daily_request_count,
            daily_known_token_lower_bound: self.daily_known_token_lower_bound,
            daily_token_usage_gap_count: self.daily_token_usage_gap_count,
            month_bucket: self.month_bucket,
            monthly_known_token_lower_bound: self.monthly_known_token_lower_bound,
            monthly_token_usage_gap_count: self.monthly_token_usage_gap_count,
        }
    }

    pub fn is_active(&self) -> bool {
        self.day_bucket.is_some()
            || self.month_bucket.is_some()
            || self.current_concurrency > 0
            || self.current_minute_request_count > 0
            || self.daily_request_count > 0
            || self.daily_known_token_lower_bound > 0
            || self.daily_token_usage_gap_count > 0
            || self.monthly_known_token_lower_bound > 0
            || self.monthly_token_usage_gap_count > 0
    }

    pub fn apply_rollup_baseline(&mut self, baseline: &ApiKeyRollupBaseline) {
        if self
            .day_bucket
            .is_none_or(|current| baseline.day_bucket > current)
        {
            self.day_bucket = Some(baseline.day_bucket);
            self.daily_request_count = baseline.daily_request_count;
            self.daily_known_token_lower_bound = baseline.daily_known_token_lower_bound;
            self.daily_token_usage_gap_count = baseline.daily_token_usage_gap_count;
        } else if self.day_bucket == Some(baseline.day_bucket) {
            self.daily_request_count = self.daily_request_count.max(baseline.daily_request_count);
            self.daily_known_token_lower_bound = self
                .daily_known_token_lower_bound
                .max(baseline.daily_known_token_lower_bound);
            self.daily_token_usage_gap_count = self
                .daily_token_usage_gap_count
                .max(baseline.daily_token_usage_gap_count);
        }

        if self
            .month_bucket
            .is_none_or(|current| baseline.month_bucket > current)
        {
            self.month_bucket = Some(baseline.month_bucket);
            self.monthly_known_token_lower_bound = baseline.monthly_known_token_lower_bound;
            self.monthly_token_usage_gap_count = baseline.monthly_token_usage_gap_count;
        } else if self.month_bucket == Some(baseline.month_bucket) {
            self.monthly_known_token_lower_bound = self
                .monthly_known_token_lower_bound
                .max(baseline.monthly_known_token_lower_bound);
            self.monthly_token_usage_gap_count = self
                .monthly_token_usage_gap_count
                .max(baseline.monthly_token_usage_gap_count);
        }
    }

    fn refresh_minute_bucket(&mut self, minute_bucket: i64) {
        if self.current_minute_bucket != Some(minute_bucket) {
            self.current_minute_bucket = Some(minute_bucket);
            self.current_minute_request_count = 0;
        }
    }

    fn check_admission_limits(
        &mut self,
        policy: &ApiKeyGovernancePolicy,
        now_ms: i64,
    ) -> Result<(), ApiKeyGovernanceAdmissionError> {
        let minute_bucket = minute_bucket_start(now_ms);
        self.refresh_minute_bucket(minute_bucket);

        if let Some(limit) = policy.rate_limit_rpm {
            let limit = u32::try_from(limit).unwrap_or(0);
            if self.current_minute_request_count >= limit {
                return Err(ApiKeyGovernanceAdmissionError::RateLimited {
                    limit: policy.rate_limit_rpm.unwrap_or_default(),
                    current: self.current_minute_request_count,
                    retry_after: retry_after_to_next_minute(now_ms),
                });
            }
        }
        if let Some(limit) = policy.quota_daily_requests {
            if self.daily_request_count >= limit {
                return Err(ApiKeyGovernanceAdmissionError::DailyRequestQuotaExceeded {
                    limit,
                    current: self.daily_request_count,
                    retry_after: retry_after_to_next_day(now_ms),
                });
            }
        }
        if let Some(limit) = policy.quota_daily_tokens {
            if self.daily_known_token_lower_bound >= limit {
                return Err(ApiKeyGovernanceAdmissionError::DailyTokenQuotaExceeded {
                    limit,
                    current: self.daily_known_token_lower_bound,
                    retry_after: retry_after_to_next_day(now_ms),
                });
            }
        }
        if let Some(limit) = policy.quota_monthly_tokens {
            if self.monthly_known_token_lower_bound >= limit {
                return Err(ApiKeyGovernanceAdmissionError::MonthlyTokenQuotaExceeded {
                    limit,
                    current: self.monthly_known_token_lower_bound,
                    retry_after: retry_after_to_next_month(now_ms),
                });
            }
        }
        Ok(())
    }

    fn record_request_admission(&mut self) {
        self.current_minute_request_count = self.current_minute_request_count.saturating_add(1);
        self.daily_request_count = self.daily_request_count.saturating_add(1);
    }

    fn sync_current_concurrency_from_leases(&mut self) {
        self.current_concurrency =
            u32::try_from(self.active_request_leases.len()).unwrap_or(u32::MAX);
    }

    pub fn prune_expired_request_leases(&mut self, now_ms: i64) {
        let previous_len = self.active_request_leases.len();
        self.active_request_leases
            .retain(|_, lease| lease.expires_at_ms > now_ms);
        if self.active_request_leases.len() != previous_len {
            self.sync_current_concurrency_from_leases();
        }
    }

    pub fn release_request_lease(&mut self, lease_id: &str) -> bool {
        let removed = self.active_request_leases.remove(lease_id).is_some();
        if removed {
            self.sync_current_concurrency_from_leases();
        }
        removed
    }

    pub fn try_begin_request(
        &mut self,
        policy: &ApiKeyGovernancePolicy,
        now_ms: i64,
        baseline: &ApiKeyRollupBaseline,
        lease_now_ms: i64,
        request_lease_ttl: Duration,
    ) -> Result<Option<ApiKeyRequestLease>, ApiKeyGovernanceAdmissionError> {
        self.apply_rollup_baseline(baseline);
        self.prune_expired_request_leases(lease_now_ms);
        self.check_admission_limits(policy, now_ms)?;

        let request_lease = match policy.max_concurrent_requests {
            Some(limit) => {
                let limit = u32::try_from(limit).unwrap_or(0);
                if self.current_concurrency >= limit {
                    return Err(ApiKeyGovernanceAdmissionError::ConcurrencyLimited {
                        limit: policy.max_concurrent_requests.unwrap_or_default(),
                        current: self.current_concurrency,
                    });
                }
                let lease_id = Uuid::new_v4().to_string();
                let ttl_ms = i64::try_from(request_lease_ttl.as_millis()).unwrap_or(i64::MAX);
                self.active_request_leases.insert(
                    lease_id.clone(),
                    ApiKeyActiveRequestLease {
                        expires_at_ms: lease_now_ms.saturating_add(ttl_ms),
                    },
                );
                self.sync_current_concurrency_from_leases();
                Some(ApiKeyRequestLease::new(policy.api_key_id, lease_id))
            }
            None => None,
        };

        self.record_request_admission();
        Ok(request_lease)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiKeyRequestLease {
    api_key_id: i64,
    lease_id: String,
}

impl ApiKeyRequestLease {
    pub fn new(api_key_id: i64, lease_id: String) -> Self {
        Self {
            api_key_id,
            lease_id,
        }
    }

    pub fn api_key_id(&self) -> i64 {
        self.api_key_id
    }

    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }
}

pub fn minute_bucket_start(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(60_000) * 60_000
}

pub fn day_bucket_start(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(86_400_000) * 86_400_000
}

fn checked_month_bucket_start(timestamp_ms: i64) -> Result<i64, ApiKeyQuotaRollupError> {
    let timestamp = Utc
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms))?;
    Utc.with_ymd_and_hms(timestamp.year(), timestamp.month(), 1, 0, 0, 0)
        .single()
        .map(|value| value.timestamp_millis())
        .ok_or(ApiKeyQuotaRollupError::TimestampOutOfRange(timestamp_ms))
}

pub fn month_bucket_start(timestamp_ms: i64) -> i64 {
    checked_month_bucket_start(timestamp_ms)
        .expect("runtime UTC timestamp should be representable as a quota month")
}

pub fn retry_after_to_next_minute(timestamp_ms: i64) -> Duration {
    duration_until(
        timestamp_ms,
        minute_bucket_start(timestamp_ms).saturating_add(60_000),
    )
}

pub fn retry_after_to_next_day(timestamp_ms: i64) -> Duration {
    duration_until(
        timestamp_ms,
        day_bucket_start(timestamp_ms).saturating_add(86_400_000),
    )
}

pub fn retry_after_to_next_month(timestamp_ms: i64) -> Duration {
    let next_month_ms = ApiKeyQuotaWindowKind::Month
        .next_window_start(timestamp_ms)
        .expect("runtime UTC timestamp should have a following quota month");
    duration_until(timestamp_ms, next_month_ms)
}

fn duration_until(timestamp_ms: i64, boundary_ms: i64) -> Duration {
    let remaining_ms = boundary_ms.saturating_sub(timestamp_ms).max(1);
    Duration::from_millis(u64::try_from(remaining_ms).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod reset_fact_tests {
    use super::{
        ApiKeyQuotaRollup, ApiKeyQuotaRollupError, ApiKeyQuotaWindowKind, ApiKeyRollupBaseline,
        ApiKeyRuntimeState, day_bucket_start, month_bucket_start, retry_after_to_next_day,
        retry_after_to_next_minute, retry_after_to_next_month,
    };
    use std::time::Duration;

    #[test]
    fn utc_reset_facts_cover_millisecond_and_calendar_boundaries() {
        const AUGUST_MINUTE_END_MS: i64 = 1_785_760_499_999;
        const DECEMBER_YEAR_END_MS: i64 = 1_767_225_599_999;
        const JANUARY_MONTH_END_MS: i64 = 1_769_903_999_999;

        assert_eq!(
            retry_after_to_next_minute(AUGUST_MINUTE_END_MS),
            Duration::from_millis(1)
        );
        assert_eq!(
            retry_after_to_next_minute(AUGUST_MINUTE_END_MS - 999),
            Duration::from_secs(1)
        );
        assert_eq!(
            retry_after_to_next_day(DECEMBER_YEAR_END_MS),
            Duration::from_millis(1)
        );
        assert_eq!(
            retry_after_to_next_month(DECEMBER_YEAR_END_MS),
            Duration::from_millis(1)
        );
        assert_eq!(
            retry_after_to_next_month(JANUARY_MONTH_END_MS),
            Duration::from_millis(1)
        );
    }

    #[test]
    fn quota_windows_are_closed_and_utc_aligned() {
        const NOW_MS: i64 = 1_744_000_123_456;
        let day_start = day_bucket_start(NOW_MS);
        let month_start = month_bucket_start(NOW_MS);

        assert_eq!(
            ApiKeyQuotaWindowKind::try_from("DAY").unwrap(),
            ApiKeyQuotaWindowKind::Day
        );
        assert_eq!(
            ApiKeyQuotaWindowKind::try_from("MONTH").unwrap(),
            ApiKeyQuotaWindowKind::Month
        );
        assert!(matches!(
            ApiKeyQuotaWindowKind::try_from("MINUTE"),
            Err(ApiKeyQuotaRollupError::UnknownWindowKind(_))
        ));
        assert!(
            ApiKeyQuotaRollup::try_new(7, ApiKeyQuotaWindowKind::Day, day_start, 2, 9, 1).is_ok()
        );
        assert!(matches!(
            ApiKeyQuotaRollup::try_new(7, ApiKeyQuotaWindowKind::Month, month_start + 1, 2, 9, 1,),
            Err(ApiKeyQuotaRollupError::MisalignedWindow { .. })
        ));
    }

    #[test]
    fn baseline_reconstructs_lower_bounds_and_gaps_for_both_windows() {
        const NOW_MS: i64 = 1_744_000_123_456;
        let rows = [
            ApiKeyQuotaRollup::try_new(
                7,
                ApiKeyQuotaWindowKind::Day,
                day_bucket_start(NOW_MS),
                3,
                17,
                2,
            )
            .unwrap(),
            ApiKeyQuotaRollup::try_new(
                7,
                ApiKeyQuotaWindowKind::Month,
                month_bucket_start(NOW_MS),
                8,
                41,
                4,
            )
            .unwrap(),
        ];
        let baseline = ApiKeyRollupBaseline::from_rollups(7, NOW_MS, &rows).unwrap();

        assert_eq!(baseline.daily_request_count, 3);
        assert_eq!(baseline.daily_known_token_lower_bound, 17);
        assert_eq!(baseline.daily_token_usage_gap_count, 2);
        assert_eq!(baseline.monthly_known_token_lower_bound, 41);
        assert_eq!(baseline.monthly_token_usage_gap_count, 4);
    }

    #[test]
    fn late_old_bucket_never_rewinds_runtime_baseline() {
        const NEWER_MS: i64 = 1_746_400_000_000;
        const OLDER_MS: i64 = 1_744_000_000_000;
        let mut state = ApiKeyRuntimeState::default();
        let newer = ApiKeyRollupBaseline {
            day_bucket: day_bucket_start(NEWER_MS),
            daily_request_count: 11,
            daily_known_token_lower_bound: 101,
            daily_token_usage_gap_count: 3,
            month_bucket: month_bucket_start(NEWER_MS),
            monthly_known_token_lower_bound: 303,
            monthly_token_usage_gap_count: 5,
        };
        state.apply_rollup_baseline(&newer);
        state.apply_rollup_baseline(&ApiKeyRollupBaseline {
            day_bucket: day_bucket_start(OLDER_MS),
            daily_request_count: 99,
            daily_known_token_lower_bound: 999,
            daily_token_usage_gap_count: 99,
            month_bucket: month_bucket_start(OLDER_MS),
            monthly_known_token_lower_bound: 999,
            monthly_token_usage_gap_count: 99,
        });

        let snapshot = state.snapshot(7);
        assert_eq!(snapshot.day_bucket, Some(newer.day_bucket));
        assert_eq!(snapshot.daily_request_count, 11);
        assert_eq!(snapshot.daily_known_token_lower_bound, 101);
        assert_eq!(snapshot.month_bucket, Some(newer.month_bucket));
        assert_eq!(snapshot.monthly_known_token_lower_bound, 303);
    }
}
