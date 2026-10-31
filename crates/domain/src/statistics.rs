//! Shared, additive contracts for the operator's request, token and money views.
//! A request contributes once to request metrics; its matching components
//! contribute independently to usage and money.

use std::{cmp::Ordering, str::FromStr};

use chrono::{Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod admin_comparison;
pub mod admin_time;
pub mod buckets;
pub mod comparison;
pub mod operations;
pub mod quality;
pub mod self_statistics;
pub mod self_time;
pub mod v22;
pub mod v24;

use crate::{
    cost::accounting::{CostAttribution, RetainedAccountingPolicy},
    enums::{DownstreamProtocol, RequestOperation, RequestRecordStatus},
};

pub const MAX_STATISTICS_RANGE_DAYS: i64 = crate::cost::analysis::MAX_ANALYSIS_RANGE_DAYS;
pub const MAX_STATISTICS_POINTS: usize = 1_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatisticsTimezone(Tz);

impl StatisticsTimezone {
    pub fn parse(value: &str) -> Result<Self, StatisticsTimeError> {
        if value.is_empty() || value.trim() != value || (value != "UTC" && !value.contains('/')) {
            return Err(StatisticsTimeError::InvalidTimezone);
        }
        Tz::from_str(value)
            .map(Self)
            .map_err(|_| StatisticsTimeError::InvalidTimezone)
    }

    pub fn from_server_config(value: Option<&str>) -> Result<Self, StatisticsTimeError> {
        value.map_or(Ok(Self(chrono_tz::UTC)), Self::parse)
    }

    pub const fn timezone(self) -> Tz {
        self.0
    }

    pub fn name(self) -> &'static str {
        self.0.name()
    }

    pub fn resolve_local(
        self,
        value: &str,
        offset_seconds: Option<i32>,
        field: TimeField,
    ) -> Result<i64, StatisticsTimeError> {
        let local = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
            .map_err(|_| StatisticsTimeError::InvalidLocalDateTime(field))?;
        match self.0.from_local_datetime(&local) {
            LocalResult::Single(value) => {
                if offset_seconds
                    .is_some_and(|offset| offset != value.offset().fix().local_minus_utc())
                {
                    return Err(StatisticsTimeError::InvalidOffset(field));
                }
                Ok(value.timestamp_millis())
            }
            LocalResult::Ambiguous(first, second) => {
                let first_offset = first.offset().fix().local_minus_utc();
                let second_offset = second.offset().fix().local_minus_utc();
                match offset_seconds {
                    Some(offset) if offset == first_offset => Ok(first.timestamp_millis()),
                    Some(offset) if offset == second_offset => Ok(second.timestamp_millis()),
                    Some(_) => Err(StatisticsTimeError::InvalidOffset(field)),
                    None => Err(StatisticsTimeError::AmbiguousLocalDateTime {
                        field,
                        first_offset_seconds: first_offset,
                        second_offset_seconds: second_offset,
                    }),
                }
            }
            LocalResult::None => Err(StatisticsTimeError::NonexistentLocalDateTime(field)),
        }
    }

    fn midnight(self, date: NaiveDate) -> Result<i64, StatisticsTimeError> {
        let mut local = date
            .and_hms_opt(0, 0, 0)
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        for _ in 0..=1_440 {
            match self.0.from_local_datetime(&local) {
                LocalResult::Single(value) => return Ok(value.timestamp_millis()),
                LocalResult::Ambiguous(first, second) => {
                    return Ok(first.timestamp_millis().min(second.timestamp_millis()));
                }
                LocalResult::None => {
                    local = local
                        .checked_add_signed(Duration::minutes(1))
                        .ok_or(StatisticsTimeError::InvalidBounds)?;
                }
            }
        }
        Err(StatisticsTimeError::InvalidBounds)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatisticsPreset {
    Today,
    Yesterday,
    ThisWeek,
    LastSevenDays,
    LastThirtyDays,
    ThisMonth,
    LastMonth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeField {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum StatisticsTimeError {
    #[error("invalid application timezone")]
    InvalidTimezone,
    #[error("invalid local date-time in {0:?}")]
    InvalidLocalDateTime(TimeField),
    #[error("local date-time does not exist in {0:?}")]
    NonexistentLocalDateTime(TimeField),
    #[error("local date-time has two offsets in {field:?}")]
    AmbiguousLocalDateTime {
        field: TimeField,
        first_offset_seconds: i32,
        second_offset_seconds: i32,
    },
    #[error("invalid UTC offset in {0:?}")]
    InvalidOffset(TimeField),
    #[error("statistics range must be non-empty and non-negative")]
    InvalidBounds,
    #[error("statistics range ends after the query snapshot")]
    FutureEnd,
    #[error("statistics range exceeds 1,827 days")]
    RangeTooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatisticsRange {
    pub start_ms: i64,
    pub end_ms: i64,
}

impl StatisticsRange {
    pub fn validate(self, snapshot_ms: i64) -> Result<Self, StatisticsTimeError> {
        Self::try_new(self.start_ms, self.end_ms, snapshot_ms)
    }

    pub fn try_new(
        start_ms: i64,
        end_ms: i64,
        snapshot_ms: i64,
    ) -> Result<Self, StatisticsTimeError> {
        if start_ms < 0 || end_ms <= start_ms || snapshot_ms < 0 {
            return Err(StatisticsTimeError::InvalidBounds);
        }
        if end_ms > snapshot_ms {
            return Err(StatisticsTimeError::FutureEnd);
        }
        if end_ms
            .checked_sub(start_ms)
            .is_none_or(|span| span > MAX_STATISTICS_RANGE_DAYS * DAY_MS)
        {
            return Err(StatisticsTimeError::RangeTooLarge);
        }
        Ok(Self { start_ms, end_ms })
    }

    pub const fn span_ms(self) -> i64 {
        self.end_ms - self.start_ms
    }

    pub fn from_custom(
        timezone: StatisticsTimezone,
        start_local: &str,
        start_offset_seconds: Option<i32>,
        end_local: &str,
        end_offset_seconds: Option<i32>,
        snapshot_ms: i64,
    ) -> Result<Self, StatisticsTimeError> {
        let start = timezone.resolve_local(start_local, start_offset_seconds, TimeField::Start)?;
        let end = timezone.resolve_local(end_local, end_offset_seconds, TimeField::End)?;
        Self::try_new(start, end, snapshot_ms)
    }

    pub fn from_preset(
        preset: StatisticsPreset,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<Self, StatisticsTimeError> {
        Self::preset_bounds(preset, timezone, snapshot_ms)?.validate(snapshot_ms)
    }

    // Personal today/month may be empty at the exact first local midnight.
    // Keep the operator's existing non-empty validation in from_preset.
    fn preset_bounds(
        preset: StatisticsPreset,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<Self, StatisticsTimeError> {
        let now = timezone
            .0
            .timestamp_millis_opt(snapshot_ms)
            .single()
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        let today = now.date_naive();
        let first_this_month = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
            .ok_or(StatisticsTimeError::InvalidBounds)?;
        let previous_month = if today.month() == 1 {
            NaiveDate::from_ymd_opt(today.year() - 1, 12, 1)
        } else {
            NaiveDate::from_ymd_opt(today.year(), today.month() - 1, 1)
        }
        .ok_or(StatisticsTimeError::InvalidBounds)?;
        let start_date = match preset {
            StatisticsPreset::Today => today,
            StatisticsPreset::Yesterday => {
                today.pred_opt().ok_or(StatisticsTimeError::InvalidBounds)?
            }
            StatisticsPreset::ThisWeek => today
                .checked_sub_signed(Duration::days(today.weekday().num_days_from_monday() as i64))
                .ok_or(StatisticsTimeError::InvalidBounds)?,
            StatisticsPreset::LastSevenDays => today
                .checked_sub_signed(Duration::days(6))
                .ok_or(StatisticsTimeError::InvalidBounds)?,
            StatisticsPreset::LastThirtyDays => today
                .checked_sub_signed(Duration::days(29))
                .ok_or(StatisticsTimeError::InvalidBounds)?,
            StatisticsPreset::ThisMonth => first_this_month,
            StatisticsPreset::LastMonth => previous_month,
        };
        let end_ms = match preset {
            StatisticsPreset::Yesterday => timezone.midnight(today)?,
            StatisticsPreset::LastMonth => timezone.midnight(first_this_month)?,
            _ => snapshot_ms,
        };
        Ok(Self {
            start_ms: timezone.midnight(start_date)?,
            end_ms,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StatisticsGranularity {
    Minute,
    FiveMinute,
    Hour,
    Day,
    Month,
}

impl StatisticsGranularity {
    pub const fn for_range(range: StatisticsRange) -> Self {
        match range.span_ms() {
            span if span <= 2 * DAY_MS => Self::FiveMinute,
            span if span <= 14 * DAY_MS => Self::Hour,
            span if span <= 366 * DAY_MS => Self::Day,
            _ => Self::Month,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WalletFilter {
    #[default]
    All,
    Debit,
    NoDebit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostFilter {
    #[default]
    All,
    Included,
    Excluded,
    Unclassified,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StatisticsFilters {
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub user_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub protocol: Option<DownstreamProtocol>,
    pub operation: Option<RequestOperation>,
    pub wallet: WalletFilter,
    pub cost: CostFilter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum StatisticsFilterError {
    #[error("provider and model filters are mutually exclusive")]
    EntityConflict,
    #[error("filter ID must be positive")]
    InvalidId,
}

impl StatisticsFilters {
    pub fn validate(self) -> Result<Self, StatisticsFilterError> {
        if self.provider_id.is_some() && self.model_id.is_some() {
            return Err(StatisticsFilterError::EntityConflict);
        }
        if [
            self.provider_id,
            self.model_id,
            self.user_id,
            self.api_key_id,
        ]
        .into_iter()
        .flatten()
        .any(|id| id <= 0)
        {
            return Err(StatisticsFilterError::InvalidId);
        }
        Ok(self)
    }

    pub fn has_component_filter(self) -> bool {
        self.provider_id.is_some()
            || self.model_id.is_some()
            || self.wallet != WalletFilter::All
            || self.cost != CostFilter::All
    }

    pub fn matches_request(
        self,
        api_key_id: i64,
        protocol: DownstreamProtocol,
        operation: RequestOperation,
    ) -> bool {
        self.user_id.is_none()
            && self.api_key_id.is_none_or(|id| id == api_key_id)
            && self.protocol.is_none_or(|value| value == protocol)
            && self.operation.is_none_or(|value| value == operation)
    }

    pub fn matches_user_request(
        self,
        user_id: i64,
        api_key_id: i64,
        protocol: DownstreamProtocol,
        operation: RequestOperation,
    ) -> bool {
        self.user_id.is_none_or(|id| id == user_id)
            && self.api_key_id.is_none_or(|id| id == api_key_id)
            && self.protocol.is_none_or(|value| value == protocol)
            && self.operation.is_none_or(|value| value == operation)
    }

    pub fn matches_component(
        self,
        provider_id: i64,
        model_id: i64,
        policy: RetainedAccountingPolicy,
    ) -> bool {
        self.provider_id.is_none_or(|id| id == provider_id)
            && self.model_id.is_none_or(|id| id == model_id)
            && policy_matches(policy, self.wallet, self.cost)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolicySignature(u8);

impl PolicySignature {
    const POLICIES: [RetainedAccountingPolicy; 6] = [
        RetainedAccountingPolicy::LegacyFree,
        RetainedAccountingPolicy::LegacyMetered,
        RetainedAccountingPolicy::Current(crate::cost::accounting::AccountingMode::ValuationOnly),
        RetainedAccountingPolicy::Current(crate::cost::accounting::AccountingMode::WalletOnly),
        RetainedAccountingPolicy::Current(crate::cost::accounting::AccountingMode::CostOnly),
        RetainedAccountingPolicy::Current(crate::cost::accounting::AccountingMode::WalletAndCost),
    ];

    pub fn add(&mut self, policy: RetainedAccountingPolicy) {
        if let Some(index) = Self::POLICIES
            .iter()
            .position(|candidate| *candidate == policy)
        {
            self.0 |= 1 << index;
        }
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits & !0b11_1111 == 0).then_some(Self(bits))
    }

    pub fn matches(self, wallet: WalletFilter, cost: CostFilter) -> bool {
        Self::POLICIES.iter().enumerate().any(|(index, policy)| {
            self.0 & (1 << index) != 0 && policy_matches(*policy, wallet, cost)
        })
    }

    pub fn matching_mask(wallet: WalletFilter, cost: CostFilter) -> u8 {
        Self::POLICIES
            .iter()
            .enumerate()
            .fold(0, |mask, (index, policy)| {
                if policy_matches(*policy, wallet, cost) {
                    mask | (1 << index)
                } else {
                    mask
                }
            })
    }
}

pub const fn policy_matches(
    policy: RetainedAccountingPolicy,
    wallet: WalletFilter,
    cost: CostFilter,
) -> bool {
    let wallet_match = match wallet {
        WalletFilter::All => true,
        WalletFilter::Debit => policy.requires_wallet(),
        WalletFilter::NoDebit => !policy.requires_wallet(),
    };
    let cost_match = match cost {
        CostFilter::All => true,
        CostFilter::Included => matches!(policy.cost_attribution(), CostAttribution::Included),
        CostFilter::Excluded => matches!(policy.cost_attribution(), CostAttribution::Excluded),
        CostFilter::Unclassified => {
            matches!(policy.cost_attribution(), CostAttribution::Unclassified)
        }
    };
    wallet_match && cost_match
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SumCount {
    pub sum: i128,
    pub count: u64,
}

impl SumCount {
    pub fn add(&mut self, sample: Option<i64>) -> Result<(), StatisticsArithmeticError> {
        let Some(sample) = sample else {
            return Ok(());
        };
        if sample < 0 {
            return Err(StatisticsArithmeticError::NegativeValue);
        }
        let sum = self
            .sum
            .checked_add(i128::from(sample))
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let count = self
            .count
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.sum = sum;
        self.count = count;
        Ok(())
    }

    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let sum = self
            .sum
            .checked_add(other.sum)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let count = self
            .count
            .checked_add(other.count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.sum = sum;
        self.count = count;
        Ok(())
    }

    pub const fn average_parts(self) -> Option<(i128, u64)> {
        if self.count == 0 {
            None
        } else {
            Some((self.sum, self.count))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheRatio {
    pub read_tokens: u128,
    pub total_input_tokens: u128,
    pub valid_components: u64,
}

impl CacheRatio {
    pub fn from_input(input: Option<u64>, read: Option<u64>) -> Self {
        match (input, read) {
            (Some(input), Some(read)) if input > 0 && read <= input => Self {
                read_tokens: u128::from(read),
                total_input_tokens: u128::from(input),
                valid_components: 1,
            },
            _ => Self::default(),
        }
    }

    pub fn add_component(
        &mut self,
        uncached: Option<u64>,
        write: Option<u64>,
        read: Option<u64>,
    ) -> Result<(), StatisticsArithmeticError> {
        let (Some(uncached), Some(write), Some(read)) = (uncached, write, read) else {
            return Ok(());
        };
        let input = u128::from(uncached)
            .checked_add(u128::from(write))
            .and_then(|v| v.checked_add(u128::from(read)))
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let read_tokens = self
            .read_tokens
            .checked_add(u128::from(read))
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let total_input_tokens = self
            .total_input_tokens
            .checked_add(input)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let valid_components = self
            .valid_components
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.read_tokens = read_tokens;
        self.total_input_tokens = total_input_tokens;
        self.valid_components = valid_components;
        Ok(())
    }

    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let read_tokens = self
            .read_tokens
            .checked_add(other.read_tokens)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let total_input_tokens = self
            .total_input_tokens
            .checked_add(other.total_input_tokens)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let valid_components = self
            .valid_components
            .checked_add(other.valid_components)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.read_tokens = read_tokens;
        self.total_input_tokens = total_input_tokens;
        self.valid_components = valid_components;
        Ok(())
    }

    pub const fn ratio_parts(self) -> Option<(u128, u128)> {
        if self.total_input_tokens == 0 {
            None
        } else {
            Some((self.read_tokens, self.total_input_tokens))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum StatisticsArithmeticError {
    #[error("statistics arithmetic overflow")]
    Overflow,
    #[error("statistics sample cannot be negative")]
    NegativeValue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestTotals {
    pub success_count: u64,
    pub error_count: u64,
    pub cancelled_count: u64,
    pub duration_ms: SumCount,
    pub ttft_ms: SumCount,
}

impl RequestTotals {
    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let mut next = *self;
        next.success_count = next
            .success_count
            .checked_add(other.success_count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.error_count = next
            .error_count
            .checked_add(other.error_count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.cancelled_count = next
            .cancelled_count
            .checked_add(other.cancelled_count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.duration_ms.merge(other.duration_ms)?;
        next.ttft_ms.merge(other.ttft_ms)?;
        *self = next;
        Ok(())
    }

    pub fn add(
        &mut self,
        status: RequestRecordStatus,
        duration_ms: i64,
        ttft_ms: Option<i64>,
    ) -> Result<(), StatisticsArithmeticError> {
        if duration_ms < 0 || ttft_ms.is_some_and(|value| value < 0) {
            return Err(StatisticsArithmeticError::NegativeValue);
        }
        let mut next = *self;
        let counter = match status {
            RequestRecordStatus::Success => &mut next.success_count,
            RequestRecordStatus::Error => &mut next.error_count,
            RequestRecordStatus::Cancelled => &mut next.cancelled_count,
        };
        *counter = counter
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.duration_ms.add(Some(duration_ms))?;
        next.ttft_ms.add(ttft_ms)?;
        *self = next;
        Ok(())
    }

    pub fn total_count(self) -> Result<u64, StatisticsArithmeticError> {
        self.success_count
            .checked_add(self.error_count)
            .and_then(|value| value.checked_add(self.cancelled_count))
            .ok_or(StatisticsArithmeticError::Overflow)
    }

    pub fn failure_count(self) -> Result<u64, StatisticsArithmeticError> {
        self.error_count
            .checked_add(self.cancelled_count)
            .ok_or(StatisticsArithmeticError::Overflow)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KnownQuantity {
    pub known_sum: u128,
    pub known_samples: u64,
    pub unknown_samples: u64,
}

impl KnownQuantity {
    pub fn add(&mut self, value: Option<u64>) -> Result<(), StatisticsArithmeticError> {
        match value {
            Some(value) => {
                let sum = self
                    .known_sum
                    .checked_add(u128::from(value))
                    .ok_or(StatisticsArithmeticError::Overflow)?;
                let count = self
                    .known_samples
                    .checked_add(1)
                    .ok_or(StatisticsArithmeticError::Overflow)?;
                self.known_sum = sum;
                self.known_samples = count;
            }
            None => {
                self.unknown_samples = self
                    .unknown_samples
                    .checked_add(1)
                    .ok_or(StatisticsArithmeticError::Overflow)?
            }
        }
        Ok(())
    }

    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let sum = self
            .known_sum
            .checked_add(other.known_sum)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let known = self
            .known_samples
            .checked_add(other.known_samples)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let unknown = self
            .unknown_samples
            .checked_add(other.unknown_samples)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.known_sum = sum;
        self.known_samples = known;
        self.unknown_samples = unknown;
        Ok(())
    }
}

/// The input leaves are mutually exclusive. A reported parent `input_total`
/// is deliberately absent, so it cannot be counted a second time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenLeafSample {
    pub uncached_input: Option<u64>,
    pub cache_write_input: Option<u64>,
    pub cache_read_input: Option<u64>,
    pub output: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenTotals {
    pub uncached_input: KnownQuantity,
    pub cache_write_input: KnownQuantity,
    pub cache_read_input: KnownQuantity,
    pub output: KnownQuantity,
    pub cache_ratio: CacheRatio,
}

impl TokenTotals {
    pub fn merge(&mut self, other: Self) -> Result<(), StatisticsArithmeticError> {
        let mut next = *self;
        next.uncached_input.merge(other.uncached_input)?;
        next.cache_write_input.merge(other.cache_write_input)?;
        next.cache_read_input.merge(other.cache_read_input)?;
        next.output.merge(other.output)?;
        next.cache_ratio.merge(other.cache_ratio)?;
        *self = next;
        Ok(())
    }

    pub fn add_component(
        &mut self,
        sample: TokenLeafSample,
    ) -> Result<(), StatisticsArithmeticError> {
        let mut next = *self;
        next.uncached_input.add(sample.uncached_input)?;
        next.cache_write_input.add(sample.cache_write_input)?;
        next.cache_read_input.add(sample.cache_read_input)?;
        next.output.add(sample.output)?;
        next.cache_ratio.add_component(
            sample.uncached_input,
            sample.cache_write_input,
            sample.cache_read_input,
        )?;
        *self = next;
        Ok(())
    }

    pub fn input_known_lower_bound(self) -> Result<u128, StatisticsArithmeticError> {
        self.uncached_input
            .known_sum
            .checked_add(self.cache_write_input.known_sum)
            .and_then(|value| value.checked_add(self.cache_read_input.known_sum))
            .ok_or(StatisticsArithmeticError::Overflow)
    }

    pub fn total_known_lower_bound(self) -> Result<u128, StatisticsArithmeticError> {
        self.input_known_lower_bound()?
            .checked_add(self.output.known_sum)
            .ok_or(StatisticsArithmeticError::Overflow)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoneyCoverage {
    pub known_usd_picos: i128,
    pub known_components: u64,
    pub unknown_amount_components: u64,
    pub missing_fx_components: u64,
    pub unclassified_components: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoneyMetric {
    Valuation,
    Cost,
    WalletDebit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoneyObservation {
    KnownUsdPicos(i64),
    AmountUnknown,
    MissingFx,
}

impl MoneyCoverage {
    pub fn observe_component(
        &mut self,
        policy: RetainedAccountingPolicy,
        metric: MoneyMetric,
        actual_debit_component: bool,
        observation: MoneyObservation,
    ) -> Result<(), StatisticsArithmeticError> {
        match metric {
            MoneyMetric::Valuation if policy.legacy_valuation_is_unrated() => {
                return self.add_unknown_amount();
            }
            MoneyMetric::Cost if policy.cost_attribution() == CostAttribution::Unclassified => {
                return self.add_unclassified();
            }
            MoneyMetric::Cost if policy.cost_attribution() != CostAttribution::Included => {
                return Ok(());
            }
            MoneyMetric::WalletDebit if !actual_debit_component => return Ok(()),
            _ => {}
        }
        match observation {
            MoneyObservation::KnownUsdPicos(amount) => self.add_known(amount),
            MoneyObservation::AmountUnknown => self.add_unknown_amount(),
            MoneyObservation::MissingFx => self.add_missing_fx(),
        }
    }

    pub fn add_known(&mut self, amount: i64) -> Result<(), StatisticsArithmeticError> {
        if amount < 0 {
            return Err(StatisticsArithmeticError::NegativeValue);
        }
        let sum = self
            .known_usd_picos
            .checked_add(i128::from(amount))
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let count = self
            .known_components
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.known_usd_picos = sum;
        self.known_components = count;
        Ok(())
    }

    pub fn add_unknown_amount(&mut self) -> Result<(), StatisticsArithmeticError> {
        self.unknown_amount_components = self
            .unknown_amount_components
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        Ok(())
    }

    pub fn add_missing_fx(&mut self) -> Result<(), StatisticsArithmeticError> {
        self.missing_fx_components = self
            .missing_fx_components
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        Ok(())
    }

    pub fn add_unclassified(&mut self) -> Result<(), StatisticsArithmeticError> {
        self.unclassified_components = self
            .unclassified_components
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        Ok(())
    }

    pub const fn complete_total(self) -> Option<i128> {
        if self.unknown_amount_components == 0 && self.missing_fx_components == 0 {
            Some(self.known_usd_picos)
        } else {
            None
        }
    }

    pub const fn known_subtotal(self) -> Option<i128> {
        if self.known_components == 0 {
            None
        } else {
            Some(self.known_usd_picos)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoneyRankRow {
    pub stable_id: i64,
    pub coverage: MoneyCoverage,
}

fn sort_money_rank(rows: &mut [MoneyRankRow]) {
    rows.sort_by(|left, right| {
        match (
            left.coverage.known_subtotal(),
            right.coverage.known_subtotal(),
        ) {
            (Some(a), Some(b)) => b.cmp(&a).then_with(|| left.stable_id.cmp(&right.stable_id)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => left.stable_id.cmp(&right.stable_id),
        }
    });
}

pub fn rank_money(rows: &mut Vec<MoneyRankRow>) {
    rows.retain(|row| row.coverage.known_subtotal().is_some());
    sort_money_rank(rows);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatencyRankRow {
    pub stable_id: i64,
    pub timing: SumCount,
}

fn sort_latency_rank(rows: &mut [LatencyRankRow]) {
    rows.sort_by(
        |left, right| match (left.timing.average_parts(), right.timing.average_parts()) {
            (Some((a, ac)), Some((b, bc))) => {
                let (a, b) = (a as u128, b as u128);
                (a / u128::from(ac))
                    .cmp(&(b / u128::from(bc)))
                    .then_with(|| {
                        ((a % u128::from(ac)) * u128::from(bc))
                            .cmp(&((b % u128::from(bc)) * u128::from(ac)))
                    })
                    .then_with(|| left.stable_id.cmp(&right.stable_id))
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => left.stable_id.cmp(&right.stable_id),
        },
    );
}

pub fn rank_latency(rows: &mut Vec<LatencyRankRow>) {
    rows.retain(|row| row.timing.count > 0 && row.timing.sum >= 0);
    sort_latency_rank(rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::accounting::AccountingMode;

    fn ms(value: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(value)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn presets_use_application_calendar_and_snapshot_end() {
        let zone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
        let now = ms("2024-03-01T12:30:00+08:00");
        let cases = [
            (StatisticsPreset::Today, "2024-03-01T00:00:00+08:00", now),
            (
                StatisticsPreset::Yesterday,
                "2024-02-29T00:00:00+08:00",
                ms("2024-03-01T00:00:00+08:00"),
            ),
            (StatisticsPreset::ThisWeek, "2024-02-26T00:00:00+08:00", now),
            (
                StatisticsPreset::LastSevenDays,
                "2024-02-24T00:00:00+08:00",
                now,
            ),
            (
                StatisticsPreset::LastThirtyDays,
                "2024-02-01T00:00:00+08:00",
                now,
            ),
            (
                StatisticsPreset::ThisMonth,
                "2024-03-01T00:00:00+08:00",
                now,
            ),
            (
                StatisticsPreset::LastMonth,
                "2024-02-01T00:00:00+08:00",
                ms("2024-03-01T00:00:00+08:00"),
            ),
        ];
        for (preset, start, end) in cases {
            assert_eq!(
                StatisticsRange::from_preset(preset, zone, now).unwrap(),
                StatisticsRange {
                    start_ms: ms(start),
                    end_ms: end,
                }
            );
        }
        assert_eq!(zone.name(), "Asia/Shanghai");
        assert_eq!(
            StatisticsTimezone::from_server_config(None).unwrap().name(),
            "UTC"
        );
        assert!(StatisticsTimezone::parse("+08:00").is_err());
    }

    #[test]
    fn custom_dst_rejects_gap_and_requires_explicit_ambiguous_offset() {
        let zone = StatisticsTimezone::parse("America/New_York").unwrap();
        assert_eq!(
            zone.resolve_local("2024-03-10T02:30:00", None, TimeField::Start),
            Err(StatisticsTimeError::NonexistentLocalDateTime(
                TimeField::Start
            ))
        );
        assert_eq!(
            zone.resolve_local("2024-11-03T01:30:00", None, TimeField::Start),
            Err(StatisticsTimeError::AmbiguousLocalDateTime {
                field: TimeField::Start,
                first_offset_seconds: -4 * 3_600,
                second_offset_seconds: -5 * 3_600,
            })
        );
        assert_eq!(
            zone.resolve_local("2024-11-03T01:30:00", Some(-4 * 3_600), TimeField::Start)
                .unwrap(),
            ms("2024-11-03T01:30:00-04:00")
        );
        assert_eq!(
            zone.resolve_local("2024-11-03T01:30:00", Some(-5 * 3_600), TimeField::Start)
                .unwrap(),
            ms("2024-11-03T01:30:00-05:00")
        );
        assert_eq!(
            zone.resolve_local("2024-11-03T01:30:00", Some(0), TimeField::Start),
            Err(StatisticsTimeError::InvalidOffset(TimeField::Start))
        );
        assert_eq!(
            zone.resolve_local("2024-02-30T00:00:00", None, TimeField::Start),
            Err(StatisticsTimeError::InvalidLocalDateTime(TimeField::Start))
        );
    }

    #[test]
    fn half_open_range_rejects_future_reverse_and_oversize() {
        let now = MAX_STATISTICS_RANGE_DAYS * DAY_MS + 10;
        assert_eq!(
            StatisticsRange::try_new(10, 10, now),
            Err(StatisticsTimeError::InvalidBounds)
        );
        assert_eq!(
            StatisticsRange::try_new(11, 10, now),
            Err(StatisticsTimeError::InvalidBounds)
        );
        assert_eq!(
            StatisticsRange::try_new(10, now + 1, now),
            Err(StatisticsTimeError::FutureEnd)
        );
        assert_eq!(
            StatisticsRange::try_new(0, MAX_STATISTICS_RANGE_DAYS * DAY_MS + 1, now),
            Err(StatisticsTimeError::RangeTooLarge)
        );
        assert_eq!(
            StatisticsRange::try_new(0, MAX_STATISTICS_RANGE_DAYS * DAY_MS, now)
                .unwrap()
                .span_ms(),
            MAX_STATISTICS_RANGE_DAYS * DAY_MS
        );
        let zone = StatisticsTimezone::parse("UTC").unwrap();
        assert_eq!(
            StatisticsRange::from_custom(
                zone,
                "2024-01-02T00:00:00",
                None,
                "2024-01-01T00:00:00",
                None,
                ms("2024-01-03T00:00:00Z")
            ),
            Err(StatisticsTimeError::InvalidBounds)
        );
    }

    #[test]
    fn granularity_thresholds_are_exact() {
        for (span, expected) in [
            (2 * DAY_MS, StatisticsGranularity::FiveMinute),
            (2 * DAY_MS + 1, StatisticsGranularity::Hour),
            (14 * DAY_MS, StatisticsGranularity::Hour),
            (14 * DAY_MS + 1, StatisticsGranularity::Day),
            (366 * DAY_MS, StatisticsGranularity::Day),
            (366 * DAY_MS + 1, StatisticsGranularity::Month),
        ] {
            assert_eq!(
                StatisticsGranularity::for_range(StatisticsRange {
                    start_ms: 0,
                    end_ms: span
                }),
                expected
            );
        }
    }

    #[test]
    fn filter_contract_rejects_unrequested_fields_and_joins_policy_on_one_component() {
        assert_eq!(
            StatisticsFilters {
                provider_id: Some(1),
                model_id: Some(2),
                ..Default::default()
            }
            .validate(),
            Err(StatisticsFilterError::EntityConflict)
        );
        assert_eq!(
            StatisticsFilters {
                api_key_id: Some(0),
                ..Default::default()
            }
            .validate(),
            Err(StatisticsFilterError::InvalidId)
        );
        assert_eq!(
            StatisticsFilters {
                user_id: Some(0),
                ..Default::default()
            }
            .validate(),
            Err(StatisticsFilterError::InvalidId)
        );
        assert!(serde_json::from_str::<StatisticsFilters>(r#"{"status":"SUCCESS"}"#).is_err());
        assert!(serde_json::from_str::<StatisticsFilters>(r#"{"wallet":"CHARGE"}"#).is_err());
        let all: StatisticsFilters = serde_json::from_str("{}").unwrap();
        assert!(!all.has_component_filter());
        assert!(all.matches_request(
            1,
            DownstreamProtocol::Openai,
            RequestOperation::Conversation
        ));
        let owner = StatisticsFilters {
            user_id: Some(7),
            api_key_id: Some(8),
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert!(!owner.matches_request(
            8,
            DownstreamProtocol::Openai,
            RequestOperation::Conversation
        ));
        assert!(owner.matches_user_request(
            7,
            8,
            DownstreamProtocol::Openai,
            RequestOperation::Conversation
        ));
        assert!(!owner.matches_user_request(
            9,
            8,
            DownstreamProtocol::Openai,
            RequestOperation::Conversation
        ));
        assert!(!owner.matches_user_request(
            7,
            9,
            DownstreamProtocol::Openai,
            RequestOperation::Conversation
        ));
        let selected = StatisticsFilters {
            provider_id: Some(7),
            api_key_id: Some(8),
            protocol: Some(DownstreamProtocol::Gemini),
            operation: Some(RequestOperation::CountTokens),
            wallet: WalletFilter::Debit,
            cost: CostFilter::Included,
            ..Default::default()
        }
        .validate()
        .unwrap();
        assert!(selected.has_component_filter());
        assert!(selected.matches_request(
            8,
            DownstreamProtocol::Gemini,
            RequestOperation::CountTokens
        ));
        assert!(!selected.matches_request(
            8,
            DownstreamProtocol::Openai,
            RequestOperation::CountTokens
        ));
        assert!(selected.matches_component(
            7,
            9,
            RetainedAccountingPolicy::Current(AccountingMode::WalletAndCost)
        ));
        assert!(!selected.matches_component(
            7,
            9,
            RetainedAccountingPolicy::Current(AccountingMode::WalletOnly)
        ));
        assert!(!selected.matches_component(
            8,
            9,
            RetainedAccountingPolicy::Current(AccountingMode::WalletAndCost)
        ));
        let mut signature = PolicySignature::default();
        signature.add(RetainedAccountingPolicy::Current(
            AccountingMode::WalletOnly,
        ));
        signature.add(RetainedAccountingPolicy::Current(AccountingMode::CostOnly));
        assert!(!signature.matches(WalletFilter::Debit, CostFilter::Included));
        assert!(signature.matches(WalletFilter::Debit, CostFilter::Excluded));
        signature.add(RetainedAccountingPolicy::Current(
            AccountingMode::WalletAndCost,
        ));
        assert!(signature.matches(WalletFilter::Debit, CostFilter::Included));
        assert!(!PolicySignature::from_bits(0b0100_0000).is_some());
        let mut historical = PolicySignature::default();
        historical.add(RetainedAccountingPolicy::LegacyMetered);
        assert!(historical.matches(WalletFilter::Debit, CostFilter::Unclassified));
        assert!(!historical.matches(WalletFilter::Debit, CostFilter::Included));
    }

    #[test]
    fn additive_sample_counts_produce_fifty_percent_cache_and_fifty_ms_ttft() {
        let mut cache = CacheRatio::default();
        cache.add_component(Some(10), Some(0), Some(10)).unwrap();
        cache.add_component(None, Some(0), Some(1_000)).unwrap();
        assert_eq!(cache.ratio_parts(), Some((10, 20)));
        let mut ttft = SumCount::default();
        ttft.add(Some(0)).unwrap();
        ttft.add(Some(100)).unwrap();
        ttft.add(None).unwrap();
        assert_eq!(ttft.average_parts(), Some((100, 2)));
        assert_eq!(SumCount::default().average_parts(), None);
        assert_eq!(CacheRatio::default().ratio_parts(), None);
        let mut rows = vec![
            LatencyRankRow {
                stable_id: 2,
                timing: SumCount { sum: 50, count: 1 },
            },
            LatencyRankRow {
                stable_id: 1,
                timing: ttft,
            },
            LatencyRankRow {
                stable_id: 3,
                timing: SumCount::default(),
            },
        ];
        rank_latency(&mut rows);
        assert_eq!(
            rows.iter().map(|row| row.stable_id).collect::<Vec<_>>(),
            [1, 2]
        );
        let mut requests = RequestTotals::default();
        requests
            .add(RequestRecordStatus::Success, 100, Some(0))
            .unwrap();
        requests
            .add(RequestRecordStatus::Error, 200, Some(100))
            .unwrap();
        requests
            .add(RequestRecordStatus::Cancelled, 300, None)
            .unwrap();
        assert_eq!(requests.total_count().unwrap(), 3);
        assert_eq!(requests.failure_count().unwrap(), 2);
        assert_eq!(requests.duration_ms.average_parts(), Some((600, 3)));
        assert_eq!(requests.ttft_ms.average_parts(), Some((100, 2)));
    }

    #[test]
    fn token_total_adds_only_leaf_quantities_and_preserves_unknowns() {
        let mut partitioned = TokenTotals::default();
        partitioned
            .add_component(TokenLeafSample {
                uncached_input: Some(10),
                cache_write_input: Some(40),
                cache_read_input: Some(50),
                output: Some(20),
            })
            .unwrap();
        assert_eq!(partitioned.input_known_lower_bound().unwrap(), 100);
        assert_eq!(partitioned.total_known_lower_bound().unwrap(), 120);
        assert_eq!(partitioned.cache_ratio.ratio_parts(), Some((50, 100)));

        let mut totals = TokenTotals::default();
        totals
            .add_component(TokenLeafSample {
                uncached_input: Some(10),
                cache_write_input: Some(0),
                cache_read_input: Some(10),
                output: Some(5),
            })
            .unwrap();
        totals
            .add_component(TokenLeafSample {
                uncached_input: None,
                cache_write_input: Some(0),
                cache_read_input: Some(0),
                output: None,
            })
            .unwrap();
        assert_eq!(totals.input_known_lower_bound().unwrap(), 20);
        assert_eq!(totals.total_known_lower_bound().unwrap(), 25);
        assert_eq!(totals.uncached_input.unknown_samples, 1);
        assert_eq!(totals.output.unknown_samples, 1);
        assert_eq!(totals.cache_ratio.ratio_parts(), Some((10, 20)));
    }

    #[test]
    fn money_coverage_keeps_known_subtotal_separate_from_complete_total() {
        let mut coverage = MoneyCoverage::default();
        coverage.add_known(10).unwrap();
        coverage.add_missing_fx().unwrap();
        coverage.add_unclassified().unwrap();
        assert_eq!(coverage.known_subtotal(), Some(10));
        assert_eq!(coverage.complete_total(), None);
        assert_eq!(coverage.unclassified_components, 1);
        let mut rows = vec![
            MoneyRankRow {
                stable_id: 2,
                coverage,
            },
            MoneyRankRow {
                stable_id: 1,
                coverage,
            },
            MoneyRankRow {
                stable_id: 3,
                coverage: MoneyCoverage::default(),
            },
        ];
        rank_money(&mut rows);
        assert_eq!(
            rows.iter().map(|row| row.stable_id).collect::<Vec<_>>(),
            [1, 2]
        );
        let mut zero = MoneyCoverage::default();
        zero.add_known(0).unwrap();
        assert_eq!(zero.complete_total(), Some(0));
        assert_eq!(zero.known_subtotal(), Some(0));
        let excluded = RetainedAccountingPolicy::Current(AccountingMode::ValuationOnly);
        let included = RetainedAccountingPolicy::Current(AccountingMode::CostOnly);
        let wallet = RetainedAccountingPolicy::Current(AccountingMode::WalletOnly);
        let mut cost = MoneyCoverage::default();
        cost.observe_component(
            excluded,
            MoneyMetric::Cost,
            false,
            MoneyObservation::MissingFx,
        )
        .unwrap();
        cost.observe_component(
            included,
            MoneyMetric::Cost,
            false,
            MoneyObservation::KnownUsdPicos(7),
        )
        .unwrap();
        assert_eq!(cost.complete_total(), Some(7));
        let mut debits = MoneyCoverage::default();
        debits
            .observe_component(
                wallet,
                MoneyMetric::WalletDebit,
                false,
                MoneyObservation::AmountUnknown,
            )
            .unwrap();
        debits
            .observe_component(
                wallet,
                MoneyMetric::WalletDebit,
                true,
                MoneyObservation::KnownUsdPicos(5),
            )
            .unwrap();
        assert_eq!(debits.complete_total(), Some(5));
        let mut historical = MoneyCoverage::default();
        historical
            .observe_component(
                RetainedAccountingPolicy::LegacyFree,
                MoneyMetric::Valuation,
                false,
                MoneyObservation::KnownUsdPicos(0),
            )
            .unwrap();
        historical
            .observe_component(
                RetainedAccountingPolicy::LegacyMetered,
                MoneyMetric::Cost,
                false,
                MoneyObservation::KnownUsdPicos(10),
            )
            .unwrap();
        assert_eq!(historical.complete_total(), None);
        assert_eq!(historical.unclassified_components, 1);
    }
}
