use chrono::{Datelike, TimeZone, Utc};
use std::collections::HashMap;
use std::time::Duration;
use uuid::Uuid;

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

#[derive(Clone, Debug, Default)]
pub struct ApiKeyRollupBaseline {
    pub day_bucket: i64,
    pub daily_request_count: i64,
    pub daily_known_token_lower_bound: i64,
    pub daily_token_usage_gap_count: i64,
    pub month_bucket: i64,
    pub monthly_known_token_lower_bound: i64,
    pub monthly_token_usage_gap_count: i64,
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
        if self.day_bucket != Some(baseline.day_bucket) {
            self.day_bucket = Some(baseline.day_bucket);
            self.daily_request_count = baseline.daily_request_count;
            self.daily_known_token_lower_bound = baseline.daily_known_token_lower_bound;
            self.daily_token_usage_gap_count = baseline.daily_token_usage_gap_count;
        } else {
            self.daily_request_count = self.daily_request_count.max(baseline.daily_request_count);
            self.daily_known_token_lower_bound = self
                .daily_known_token_lower_bound
                .max(baseline.daily_known_token_lower_bound);
            self.daily_token_usage_gap_count = self
                .daily_token_usage_gap_count
                .max(baseline.daily_token_usage_gap_count);
        }

        if self.month_bucket != Some(baseline.month_bucket) {
            self.month_bucket = Some(baseline.month_bucket);
            self.monthly_known_token_lower_bound = baseline.monthly_known_token_lower_bound;
            self.monthly_token_usage_gap_count = baseline.monthly_token_usage_gap_count;
        } else {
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

pub fn month_bucket_start(timestamp_ms: i64) -> i64 {
    let timestamp = Utc
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .unwrap_or_else(Utc::now);
    Utc.with_ymd_and_hms(timestamp.year(), timestamp.month(), 1, 0, 0, 0)
        .single()
        .expect("month bucket should be valid")
        .timestamp_millis()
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
    let timestamp = Utc
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .unwrap_or_else(Utc::now);
    let (year, month) = if timestamp.month() == 12 {
        (timestamp.year().saturating_add(1), 1)
    } else {
        (timestamp.year(), timestamp.month() + 1)
    };
    let next_month_ms = Utc
        .with_ymd_and_hms(year, month, 1, 0, 0, 0)
        .single()
        .expect("next month boundary should be valid")
        .timestamp_millis();
    duration_until(timestamp_ms, next_month_ms)
}

fn duration_until(timestamp_ms: i64, boundary_ms: i64) -> Duration {
    let remaining_ms = boundary_ms.saturating_sub(timestamp_ms).max(1);
    Duration::from_millis(u64::try_from(remaining_ms).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod reset_fact_tests {
    use super::{retry_after_to_next_day, retry_after_to_next_minute, retry_after_to_next_month};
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
}
