use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use std::{fmt, str::FromStr};

use super::*;
use crate::credit::{
    CreditReplenishmentInterval, CreditReplenishmentMode, ManagerAmountMicros, cycle_containing,
    next_cycle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditTermsV2 {
    mode: CreditReplenishmentMode,
    amount_picos: i64,
    cap_amount_picos: Option<i64>,
}
impl CreditTermsV2 {
    pub fn try_new(
        mode: CreditReplenishmentMode,
        amount_picos: i64,
        cap_amount_picos: Option<i64>,
    ) -> Result<Self, CreditErrorV2> {
        if amount_picos <= 0
            || cap_amount_picos.is_some_and(|c| c <= 0)
            || mode == CreditReplenishmentMode::TopUpTo && cap_amount_picos.is_some()
        {
            return Err(CreditErrorV2::Invalid("replenishment terms"));
        }
        Ok(Self {
            mode,
            amount_picos,
            cap_amount_picos,
        })
    }
    pub const fn mode(self) -> CreditReplenishmentMode {
        self.mode
    }
    pub const fn amount_picos(self) -> i64 {
        self.amount_picos
    }
    pub const fn cap_amount_picos(self) -> Option<i64> {
        self.cap_amount_picos
    }
    pub fn apply(self, balance: i64) -> Result<(i64, i64), CreditErrorV2> {
        let balance_wide = i128::from(balance);
        let grant = match (self.mode, self.cap_amount_picos) {
            (CreditReplenishmentMode::FixedGrant, None) => i128::from(self.amount_picos),
            (CreditReplenishmentMode::FixedGrant, Some(cap)) => (i128::from(cap) - balance_wide)
                .max(0)
                .min(i128::from(self.amount_picos)),
            (CreditReplenishmentMode::TopUpTo, None) => {
                (i128::from(self.amount_picos) - balance_wide).max(0)
            }
            _ => return Err(CreditErrorV2::Invalid("replenishment terms")),
        };
        let grant = i64::try_from(grant).map_err(|_| CreditErrorV2::Overflow)?;
        Ok((
            grant,
            balance.checked_add(grant).ok_or(CreditErrorV2::Overflow)?,
        ))
    }
}

/// The management input exposes no timezone. The service supplies its IANA zone.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditPlanInputV2 {
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub grant_amount_micros: Option<i64>,
    pub cap_amount_micros: Option<i64>,
    pub target_amount_micros: Option<i64>,
}
impl CreditPlanInputV2 {
    pub fn validate(&self, timezone: Tz) -> Result<CreditPlanRulesV2, CreditErrorV2> {
        let micros = |v| ManagerAmountMicros::try_new(v)?.to_picos();
        let (amount, cap) = match self.mode {
            CreditReplenishmentMode::FixedGrant if self.target_amount_micros.is_none() => (
                micros(
                    self.grant_amount_micros
                        .ok_or(CreditErrorV2::Invalid("grant required"))?,
                )?,
                self.cap_amount_micros.map(micros).transpose()?,
            ),
            CreditReplenishmentMode::TopUpTo
                if self.grant_amount_micros.is_none() && self.cap_amount_micros.is_none() =>
            {
                (
                    micros(
                        self.target_amount_micros
                            .ok_or(CreditErrorV2::Invalid("target required"))?,
                    )?,
                    None,
                )
            }
            _ => return Err(CreditErrorV2::Invalid("mode-specific plan input")),
        };
        Ok(CreditPlanRulesV2::new(
            CreditTermsV2::try_new(self.mode, amount, cap)?,
            self.interval,
            timezone,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPlanRulesV2 {
    terms: CreditTermsV2,
    interval: CreditReplenishmentInterval,
    timezone: Tz,
}
impl CreditPlanRulesV2 {
    pub const fn new(
        terms: CreditTermsV2,
        interval: CreditReplenishmentInterval,
        timezone: Tz,
    ) -> Self {
        Self {
            terms,
            interval,
            timezone,
        }
    }
    pub const fn terms(&self) -> CreditTermsV2 {
        self.terms
    }
    pub const fn interval(&self) -> CreditReplenishmentInterval {
        self.interval
    }
    pub const fn timezone(&self) -> Tz {
        self.timezone
    }
    pub fn with_timezone(&self, timezone: Tz) -> Self {
        Self {
            timezone,
            ..self.clone()
        }
    }
    pub fn window_at(&self, now: i64) -> Result<CreditCycleWindowV2, CreditErrorV2> {
        timestamp(now)?;
        let instant = Utc
            .timestamp_millis_opt(now)
            .single()
            .ok_or(CreditErrorV2::Invalid("calendar timestamp"))?;
        let current = cycle_containing(self.interval, self.timezone, instant)?;
        let next = next_cycle(&current)?;
        if current.scheduled_at_ms > now || next.scheduled_at_ms <= now {
            return Err(CreditErrorV2::Integrity("natural cycle boundaries"));
        }
        Ok(CreditCycleWindowV2 {
            key: current.local_cycle_key.parse()?,
            starts_at: current.scheduled_at_ms,
            next_at: next.scheduled_at_ms,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleKeyV2 {
    interval: CreditReplenishmentInterval,
    local_start: NaiveDate,
}
impl CreditCycleKeyV2 {
    pub const fn interval(&self) -> CreditReplenishmentInterval {
        self.interval
    }
    pub const fn local_start(&self) -> NaiveDate {
        self.local_start
    }
    pub(super) fn already_covers(&self, current: &Self) -> bool {
        self.interval == current.interval && self.local_start >= current.local_start
    }
}
impl fmt::Display for CreditCycleKeyV2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.interval {
            CreditReplenishmentInterval::Daily => "DAILY",
            CreditReplenishmentInterval::Weekly => "WEEKLY",
            CreditReplenishmentInterval::Monthly => "MONTHLY",
        };
        write!(f, "{prefix}:{}", self.local_start.format("%Y-%m-%d"))
    }
}
impl FromStr for CreditCycleKeyV2 {
    type Err = CreditErrorV2;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() > 32 {
            return Err(CreditErrorV2::Invalid("cycle key"));
        }
        let (prefix, date) = s
            .split_once(':')
            .ok_or(CreditErrorV2::Invalid("cycle key"))?;
        let interval = match prefix {
            "DAILY" => CreditReplenishmentInterval::Daily,
            "WEEKLY" => CreditReplenishmentInterval::Weekly,
            "MONTHLY" => CreditReplenishmentInterval::Monthly,
            _ => return Err(CreditErrorV2::Invalid("cycle key interval")),
        };
        let local_start = NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map_err(|_| CreditErrorV2::Invalid("cycle key date"))?;
        let key = Self {
            interval,
            local_start,
        };
        if key.to_string() != s
            || match interval {
                CreditReplenishmentInterval::Daily => false,
                CreditReplenishmentInterval::Weekly => {
                    local_start.weekday().num_days_from_monday() != 0
                }
                CreditReplenishmentInterval::Monthly => local_start.day() != 1,
            }
        {
            return Err(CreditErrorV2::Invalid("cycle key boundary"));
        }
        Ok(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleWindowV2 {
    pub key: CreditCycleKeyV2,
    pub starts_at: i64,
    pub next_at: i64,
}
