//! Reusable, immutable schedule versions for periodic pricing.
//!
//! A schedule determines only whether an alternate profile applies. Prices
//! remain owned by the Rate Card, and date overrides belong to each immutable
//! schedule version.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

mod lifecycle;
pub use lifecycle::*;

use crate::canonical::{CanonicalJsonCodec, CanonicalJsonError, MAX_CANONICAL_JSON_DEPTH};

pub const MAX_BASE_RULES: usize = 64;
pub const MAX_TOTAL_INTERVALS: usize = 64;
pub const MAX_TOTAL_DATE_OVERRIDES: usize = 4096;
pub const MAX_SCHEDULE_PAYLOAD_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BaseDayKind {
    EveryDay,
    MondayToFriday,
    SaturdayAndSunday,
}

impl BaseDayKind {
    fn includes(self, weekday: chrono::Weekday) -> bool {
        match self {
            Self::EveryDay => true,
            Self::MondayToFriday => weekday.number_from_monday() <= 5,
            Self::SaturdayAndSunday => weekday.number_from_monday() >= 6,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinuteInterval {
    pub start_minute: u16,
    pub end_minute: u16,
}

impl MinuteInterval {
    fn contains(self, minute: u16) -> bool {
        self.start_minute <= minute && minute < self.end_minute
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseRule {
    pub rule_key: String,
    pub name: String,
    pub day_kind: BaseDayKind,
    pub intervals: Vec<MinuteInterval>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncludedDate {
    pub date: String,
    pub rule_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingSchedulePayload {
    pub timezone: String,
    pub rules: Vec<BaseRule>,
    pub include_dates: Vec<IncludedDate>,
    pub exclude_dates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingSchedule {
    payload: PricingSchedulePayload,
    canonical: String,
    timezone: Tz,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MatchReason {
    ExcludedDate,
    IncludedDate,
    BaseRule,
    NoMatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingSchedulePreview {
    pub schedule_id: Option<i64>,
    pub version_id: Option<i64>,
    pub pricing_at: i64,
    pub timezone: String,
    pub local_date: String,
    pub local_datetime: String,
    pub matched: bool,
    pub reason: MatchReason,
    pub rule_keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PricingScheduleError {
    #[error("schedule metadata is invalid")]
    InvalidMetadata,
    #[error("schedule timezone is invalid")]
    InvalidTimezone,
    #[error("schedule rule is invalid")]
    InvalidRule,
    #[error("schedule interval is invalid")]
    InvalidInterval,
    #[error("schedule intervals overlap within a rule")]
    OverlappingIntervals,
    #[error("schedule date is invalid")]
    InvalidDate,
    #[error("included date maps to different rules")]
    ConflictingIncludedDate,
    #[error("included date refers to a missing rule")]
    UnknownRuleKey,
    #[error("schedule has too many base rules")]
    TooManyRules,
    #[error("schedule has too many intervals")]
    TooManyIntervals,
    #[error("schedule has too many date overrides")]
    TooManyDates,
    #[error("schedule payload exceeds its byte limit")]
    PayloadTooLarge,
    #[error("schedule timeline is invalid")]
    InvalidTimeline,
    #[error("schedule already has a future version")]
    FutureVersionExists,
    #[error("schedule revision changed")]
    RevisionConflict,
    #[error("schedule is archived")]
    Archived,
    #[error("schedule version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("schedule has no effective version")]
    NoEffectiveVersion,
    #[error("pricing_at is invalid")]
    InvalidTimestamp,
    #[error("schedule value overflowed")]
    Overflow,
    #[error("schedule physical deletion is not allowed")]
    DeleteNotAllowed,
}

fn parse_date(value: &str) -> Result<NaiveDate, PricingScheduleError> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return Err(PricingScheduleError::InvalidDate);
    }
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| PricingScheduleError::InvalidDate)?;
    if date.year() < 1 {
        return Err(PricingScheduleError::InvalidDate);
    }
    Ok(date)
}

fn valid_rule_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
        })
}

impl ValidatedPricingSchedule {
    pub fn try_new(mut payload: PricingSchedulePayload) -> Result<Self, PricingScheduleError> {
        let timezone = payload
            .timezone
            .parse::<Tz>()
            .map_err(|_| PricingScheduleError::InvalidTimezone)?;
        if payload.rules.is_empty() || payload.rules.len() > MAX_BASE_RULES {
            return Err(if payload.rules.is_empty() {
                PricingScheduleError::InvalidRule
            } else {
                PricingScheduleError::TooManyRules
            });
        }
        let mut keys = BTreeSet::new();
        let mut interval_count = 0usize;
        for rule in &mut payload.rules {
            if !valid_rule_key(&rule.rule_key)
                || !keys.insert(rule.rule_key.clone())
                || rule.name.is_empty()
                || rule.name.trim() != rule.name
                || rule.name.len() > 120
                || rule.name.chars().any(char::is_control)
                || rule.intervals.is_empty()
            {
                return Err(PricingScheduleError::InvalidRule);
            }
            rule.intervals.sort_unstable();
            rule.intervals.dedup();
            if rule.intervals.iter().any(|interval| {
                interval.start_minute >= interval.end_minute || interval.end_minute > 1440
            }) {
                return Err(PricingScheduleError::InvalidInterval);
            }
            if rule
                .intervals
                .windows(2)
                .any(|pair| pair[0].end_minute > pair[1].start_minute)
            {
                return Err(PricingScheduleError::OverlappingIntervals);
            }
            interval_count = interval_count
                .checked_add(rule.intervals.len())
                .ok_or(PricingScheduleError::TooManyIntervals)?;
        }
        if interval_count > MAX_TOTAL_INTERVALS {
            return Err(PricingScheduleError::TooManyIntervals);
        }
        payload
            .rules
            .sort_by(|left, right| left.rule_key.cmp(&right.rule_key));

        let mut included = BTreeMap::<String, String>::new();
        for entry in &payload.include_dates {
            parse_date(&entry.date)?;
            if !keys.contains(&entry.rule_key) {
                return Err(PricingScheduleError::UnknownRuleKey);
            }
            if included
                .insert(entry.date.clone(), entry.rule_key.clone())
                .is_some_and(|old| old != entry.rule_key)
            {
                return Err(PricingScheduleError::ConflictingIncludedDate);
            }
        }
        let mut excluded = BTreeSet::new();
        for date in &payload.exclude_dates {
            parse_date(date)?;
            excluded.insert(date.clone());
        }
        if included.len() + excluded.len() > MAX_TOTAL_DATE_OVERRIDES {
            return Err(PricingScheduleError::TooManyDates);
        }
        payload.include_dates = included
            .into_iter()
            .map(|(date, rule_key)| IncludedDate { date, rule_key })
            .collect();
        payload.exclude_dates = excluded.into_iter().collect();
        let canonical_bytes =
            CanonicalJsonCodec::try_new(MAX_SCHEDULE_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| PricingScheduleError::PayloadTooLarge)?
                .encode(&payload)
                .map_err(|error| match error {
                    CanonicalJsonError::OutputTooLarge => PricingScheduleError::PayloadTooLarge,
                    _ => PricingScheduleError::InvalidRule,
                })?;
        let canonical = String::from_utf8(canonical_bytes.into_vec())
            .map_err(|_| PricingScheduleError::InvalidRule)?;
        Ok(Self {
            payload,
            canonical,
            timezone,
        })
    }

    pub fn from_json(input: &str) -> Result<Self, PricingScheduleError> {
        let codec =
            CanonicalJsonCodec::try_new(MAX_SCHEDULE_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| PricingScheduleError::PayloadTooLarge)?;
        let payload = codec
            .decode(input.as_bytes())
            .map_err(|error| match error {
                CanonicalJsonError::InputTooLarge => PricingScheduleError::PayloadTooLarge,
                _ => PricingScheduleError::InvalidRule,
            })?;
        Self::try_new(payload)
    }

    pub fn payload(&self) -> &PricingSchedulePayload {
        &self.payload
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }

    pub fn preview_at(
        &self,
        pricing_at: i64,
        schedule_id: Option<i64>,
        version_id: Option<i64>,
    ) -> Result<PricingSchedulePreview, PricingScheduleError> {
        if pricing_at < 0 {
            return Err(PricingScheduleError::InvalidTimestamp);
        }
        let utc = DateTime::<Utc>::from_timestamp_millis(pricing_at)
            .ok_or(PricingScheduleError::InvalidTimestamp)?;
        let local = utc.with_timezone(&self.timezone);
        let date = local.date_naive().format("%Y-%m-%d").to_string();
        let minute = u16::try_from(local.hour() * 60 + local.minute())
            .map_err(|_| PricingScheduleError::InvalidTimestamp)?;
        let (matched, reason, rule_keys) =
            if self.payload.exclude_dates.binary_search(&date).is_ok() {
                (false, MatchReason::ExcludedDate, vec![])
            } else if let Ok(index) = self
                .payload
                .include_dates
                .binary_search_by(|entry| entry.date.cmp(&date))
            {
                let key = &self.payload.include_dates[index].rule_key;
                let rule = self
                    .payload
                    .rules
                    .iter()
                    .find(|rule| &rule.rule_key == key)
                    .ok_or(PricingScheduleError::UnknownRuleKey)?;
                (
                    rule.intervals
                        .iter()
                        .any(|interval| interval.contains(minute)),
                    MatchReason::IncludedDate,
                    vec![key.clone()],
                )
            } else {
                let matching = self
                    .payload
                    .rules
                    .iter()
                    .filter(|rule| {
                        rule.day_kind.includes(local.weekday())
                            && rule
                                .intervals
                                .iter()
                                .any(|interval| interval.contains(minute))
                    })
                    .map(|rule| rule.rule_key.clone())
                    .collect::<Vec<_>>();
                if matching.is_empty() {
                    (false, MatchReason::NoMatch, matching)
                } else {
                    (true, MatchReason::BaseRule, matching)
                }
            };
        Ok(PricingSchedulePreview {
            schedule_id,
            version_id,
            pricing_at,
            timezone: self.payload.timezone.clone(),
            local_date: date,
            local_datetime: local.to_rfc3339(),
            matched,
            reason,
            rule_keys,
        })
    }

    /// The next UTC second is a conservative invalidation point. It is safe
    /// through midnight, non-hour timezone jumps and repeated local minutes.
    /// A later service may skip recapture when the publishing generation and
    /// observed match are unchanged.
    pub fn next_safe_boundary(&self, pricing_at: i64) -> Result<i64, PricingScheduleError> {
        self.preview_at(pricing_at, None, None)?;
        pricing_at
            .checked_div(1000)
            .and_then(|seconds| seconds.checked_add(1))
            .and_then(|seconds| seconds.checked_mul(1000))
            .ok_or(PricingScheduleError::Overflow)
    }
}

#[cfg(any(test, feature = "test-support"))]
#[cfg(test)]
mod tests;
