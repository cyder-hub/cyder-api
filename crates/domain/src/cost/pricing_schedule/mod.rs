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

pub mod v2;

use crate::canonical::{
    CanonicalJsonCodec, CanonicalJsonError, ContentDigest, MAX_CANONICAL_JSON_DEPTH,
};

pub const PRICING_SCHEDULE_SCHEMA_VERSION: u32 = 1;
pub const PRICING_SCHEDULE_DIGEST_DOMAIN: &str = "pricing_schedule.v1";
pub const MAX_BASE_RULES: usize = 64;
pub const MAX_TOTAL_INTERVALS: usize = 64;
pub const MAX_TOTAL_DATE_OVERRIDES: usize = 4096;
pub const MAX_SCHEDULE_PAYLOAD_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BaseDayKindV1 {
    EveryDay,
    MondayToFriday,
    SaturdayAndSunday,
}

impl BaseDayKindV1 {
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
pub struct MinuteIntervalV1 {
    pub start_minute: u16,
    pub end_minute: u16,
}

impl MinuteIntervalV1 {
    fn contains(self, minute: u16) -> bool {
        self.start_minute <= minute && minute < self.end_minute
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseRuleV1 {
    pub rule_key: String,
    pub name: String,
    pub day_kind: BaseDayKindV1,
    pub intervals: Vec<MinuteIntervalV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncludedDateV1 {
    pub date: String,
    pub rule_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingSchedulePayloadV1 {
    pub timezone: String,
    pub rules: Vec<BaseRuleV1>,
    pub include_dates: Vec<IncludedDateV1>,
    pub exclude_dates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedPricingScheduleV1 {
    payload: PricingSchedulePayloadV1,
    canonical: String,
    digest: ContentDigest,
    timezone: Tz,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MatchReasonV1 {
    ExcludedDate,
    IncludedDate,
    BaseRule,
    NoMatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingSchedulePreviewV1 {
    pub schedule_id: Option<i64>,
    pub version_id: Option<i64>,
    pub pricing_at: i64,
    pub timezone: String,
    pub local_date: String,
    pub local_datetime: String,
    pub matched: bool,
    pub reason: MatchReasonV1,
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

impl ValidatedPricingScheduleV1 {
    pub fn try_new(mut payload: PricingSchedulePayloadV1) -> Result<Self, PricingScheduleError> {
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
            .map(|(date, rule_key)| IncludedDateV1 { date, rule_key })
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
        let digest = ContentDigest::compute(
            PRICING_SCHEDULE_DIGEST_DOMAIN,
            PRICING_SCHEDULE_SCHEMA_VERSION,
            &canonical_bytes,
        )
        .map_err(|_| PricingScheduleError::InvalidRule)?;
        let canonical = String::from_utf8(canonical_bytes.into_vec())
            .map_err(|_| PricingScheduleError::InvalidRule)?;
        Ok(Self {
            payload,
            canonical,
            digest,
            timezone,
        })
    }

    pub fn decode(canonical: &str, digest: ContentDigest) -> Result<Self, PricingScheduleError> {
        let codec =
            CanonicalJsonCodec::try_new(MAX_SCHEDULE_PAYLOAD_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .map_err(|_| PricingScheduleError::PayloadTooLarge)?;
        let payload = codec
            .decode::<PricingSchedulePayloadV1>(canonical.as_bytes())
            .map_err(|_| PricingScheduleError::InvalidRule)?;
        let expected = Self::try_new(payload)?;
        if expected.canonical != canonical || expected.digest != digest {
            return Err(PricingScheduleError::InvalidRule);
        }
        Ok(expected)
    }

    pub fn payload(&self) -> &PricingSchedulePayloadV1 {
        &self.payload
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }
    pub const fn digest(&self) -> ContentDigest {
        self.digest
    }

    pub fn preview_at(
        &self,
        pricing_at: i64,
        schedule_id: Option<i64>,
        version_id: Option<i64>,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleError> {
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
                (false, MatchReasonV1::ExcludedDate, vec![])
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
                    MatchReasonV1::IncludedDate,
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
                    (false, MatchReasonV1::NoMatch, matching)
                } else {
                    (true, MatchReasonV1::BaseRule, matching)
                }
            };
        Ok(PricingSchedulePreviewV1 {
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

// Source fixture metadata; Current metadata lives in v2.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingScheduleRootV1 {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub current_version_id: Option<i64>,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingScheduleVersionV1 {
    pub id: i64,
    pub schedule_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub created_at: i64,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub schema_version: u32,
    pub canonical_payload: String,
    pub payload_digest: ContentDigest,
}

impl PricingScheduleVersionV1 {
    pub fn validated_payload(&self) -> Result<ValidatedPricingScheduleV1, PricingScheduleError> {
        if self.schema_version != PRICING_SCHEDULE_SCHEMA_VERSION {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        ValidatedPricingScheduleV1::decode(&self.canonical_payload, self.payload_digest)
    }

    pub fn preview_at(
        &self,
        pricing_at: i64,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleError> {
        self.validated_payload()?
            .preview_at(pricing_at, Some(self.schedule_id), Some(self.id))
    }
}

// Source fixture metadata; Current metadata lives in v2.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingScheduleAggregateV1 {
    pub root: PricingScheduleRootV1,
    pub versions: Vec<PricingScheduleVersionV1>,
}

// Source fixture metadata; Current metadata lives in v2.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PricingScheduleVersionPlanV1 {
    Create {
        expected_revision: i64,
        new_revision: i64,
        version: PricingScheduleVersionV1,
    },
}

// Source fixture metadata; Current metadata lives in v2.
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PricingScheduleCancellationPlanV1 {
    Cancel {
        expected_revision: i64,
        new_revision: i64,
        version_id: i64,
        cancelled_at: i64,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PricingScheduleDeleteReferencesV1 {
    pub rate_card_count: usize,
    pub cost_fact_count: usize,
}

#[cfg(any(test, feature = "test-support"))]
impl PricingScheduleAggregateV1 {
    pub fn validate(&self, now: i64) -> Result<(), PricingScheduleError> {
        let root = &self.root;
        if now < 0
            || root.id <= 0
            || !valid_rule_key(&root.name_key)
            || root.name.is_empty()
            || root.name.trim() != root.name
            || root.name.len() > 120
            || root.name.chars().any(char::is_control)
            || root.description.as_ref().is_some_and(|description| {
                description.len() > 1000 || description.chars().any(char::is_control)
            })
            || root.revision < 0
            || root.created_at < 0
            || root.updated_at < root.created_at
            || root.archived_at.is_some_and(|archived_at| {
                archived_at < root.created_at || archived_at > root.updated_at
            })
        {
            return Err(PricingScheduleError::InvalidMetadata);
        }
        let mut ids = BTreeSet::new();
        let mut version_nos = BTreeSet::new();
        let mut live_effective = BTreeSet::new();
        let mut future_count = 0;
        for version in &self.versions {
            if version.id <= 0
                || version.schedule_id != root.id
                || version.version_no <= 0
                || version.effective_from < 0
                || version.created_at < 0
                || version.created_at > version.effective_from
                || !ids.insert(version.id)
                || !version_nos.insert(version.version_no)
                || version.cancelled_at.is_some() != version.cancellation_reason.is_some()
                || version.cancellation_reason.as_ref().is_some_and(|reason| {
                    reason.is_empty() || reason.len() > 500 || reason.chars().any(char::is_control)
                })
            {
                return Err(PricingScheduleError::InvalidTimeline);
            }
            if let Some(cancelled_at) = version.cancelled_at {
                if cancelled_at < version.created_at || cancelled_at >= version.effective_from {
                    return Err(PricingScheduleError::InvalidTimeline);
                }
            } else {
                if !live_effective.insert(version.effective_from) {
                    return Err(PricingScheduleError::InvalidTimeline);
                }
                future_count += usize::from(version.effective_from > now);
            }
            version.validated_payload()?;
        }
        if future_count > 1 {
            return Err(PricingScheduleError::FutureVersionExists);
        }
        let latest_id = self
            .versions
            .iter()
            .max_by_key(|version| version.version_no)
            .map(|version| version.id);
        if root.current_version_id != latest_id {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        Ok(())
    }

    pub fn effective_version(
        &self,
        pricing_at: i64,
    ) -> Result<&PricingScheduleVersionV1, PricingScheduleError> {
        if pricing_at < 0 {
            return Err(PricingScheduleError::InvalidTimestamp);
        }
        self.versions
            .iter()
            .filter(|version| {
                version.cancelled_at.is_none() && version.effective_from <= pricing_at
            })
            .max_by_key(|version| (version.effective_from, version.id))
            .ok_or(PricingScheduleError::NoEffectiveVersion)
    }

    pub fn preview_at(
        &self,
        pricing_at: i64,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleError> {
        self.effective_version(pricing_at)?.preview_at(pricing_at)
    }

    pub fn next_safe_boundary(&self, pricing_at: i64) -> Result<i64, PricingScheduleError> {
        let version = self.effective_version(pricing_at)?;
        let second_boundary = version
            .validated_payload()?
            .next_safe_boundary(pricing_at)?;
        Ok(self
            .versions
            .iter()
            .filter(|candidate| {
                candidate.cancelled_at.is_none() && candidate.effective_from > pricing_at
            })
            .map(|candidate| candidate.effective_from)
            .min()
            .map_or(second_boundary, |effective_from| {
                second_boundary.min(effective_from)
            }))
    }

    pub fn plan_version(
        &self,
        expected_revision: i64,
        version_id: i64,
        effective_from: i64,
        payload: ValidatedPricingScheduleV1,
        now: i64,
    ) -> Result<PricingScheduleVersionPlanV1, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(PricingScheduleError::Archived);
        }
        if version_id <= 0
            || self.versions.iter().any(|version| version.id == version_id)
            || effective_from < now
        {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        if effective_from > now
            && self
                .versions
                .iter()
                .any(|version| version.cancelled_at.is_none() && version.effective_from > now)
        {
            return Err(PricingScheduleError::FutureVersionExists);
        }
        if self.versions.iter().any(|version| {
            version.cancelled_at.is_none() && version.effective_from == effective_from
        }) {
            return Err(PricingScheduleError::InvalidTimeline);
        }
        let version_no = self
            .versions
            .iter()
            .map(|version| version.version_no)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(PricingScheduleError::Overflow)?;
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(PricingScheduleError::Overflow)?;
        Ok(PricingScheduleVersionPlanV1::Create {
            expected_revision,
            new_revision,
            version: PricingScheduleVersionV1 {
                id: version_id,
                schedule_id: self.root.id,
                version_no,
                effective_from,
                created_at: now,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
                canonical_payload: payload.canonical,
                payload_digest: payload.digest,
            },
        })
    }

    pub fn plan_cancel(
        &self,
        expected_revision: i64,
        version_id: i64,
        now: i64,
        reason: String,
    ) -> Result<PricingScheduleCancellationPlanV1, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or(PricingScheduleError::CancellationNotAllowed)?;
        let reason = reason.trim().to_owned();
        if version.cancelled_at.is_some()
            || now < version.created_at
            || now >= version.effective_from
            || reason.is_empty()
            || reason.len() > 500
            || reason.chars().any(char::is_control)
        {
            return Err(PricingScheduleError::CancellationNotAllowed);
        }
        Ok(PricingScheduleCancellationPlanV1::Cancel {
            expected_revision,
            new_revision: expected_revision
                .checked_add(1)
                .ok_or(PricingScheduleError::Overflow)?,
            version_id,
            cancelled_at: now,
            reason,
        })
    }

    pub fn validate_archive(
        &self,
        expected_revision: i64,
        now: i64,
    ) -> Result<i64, PricingScheduleError> {
        self.validate(now)?;
        if self.root.revision != expected_revision {
            return Err(PricingScheduleError::RevisionConflict);
        }
        if self.root.archived_at.is_some() {
            return Err(PricingScheduleError::Archived);
        }
        expected_revision
            .checked_add(1)
            .ok_or(PricingScheduleError::Overflow)
    }

    pub fn validate_physical_delete(
        &self,
        now: i64,
        references: PricingScheduleDeleteReferencesV1,
    ) -> Result<(), PricingScheduleError> {
        self.validate(now)?;
        if references.rate_card_count > 0
            || references.cost_fact_count > 0
            || self
                .versions
                .iter()
                .any(|version| version.cancelled_at.is_none() && version.effective_from <= now)
            || self
                .versions
                .iter()
                .any(|version| version.effective_from > now && version.cancelled_at.is_none())
        {
            return Err(PricingScheduleError::DeleteNotAllowed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
