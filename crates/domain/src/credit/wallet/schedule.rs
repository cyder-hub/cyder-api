use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use std::{fmt, str::FromStr};

use super::*;
use crate::credit::{
    CreditReplenishmentInterval, CreditReplenishmentMode, ManagerAmountMicros, cycle_containing,
    next_cycle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditTerms {
    mode: CreditReplenishmentMode,
    amount_picos: i64,
    cap_amount_picos: Option<i64>,
}
impl CreditTerms {
    pub fn try_new(
        mode: CreditReplenishmentMode,
        amount_picos: i64,
        cap_amount_picos: Option<i64>,
    ) -> Result<Self, CreditError> {
        if amount_picos <= 0
            || cap_amount_picos.is_some_and(|c| c <= 0)
            || mode == CreditReplenishmentMode::TopUpTo && cap_amount_picos.is_some()
        {
            return Err(CreditError::Invalid("replenishment terms"));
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
    pub fn apply(self, balance: i64) -> Result<(i64, i64), CreditError> {
        let balance_wide = i128::from(balance);
        let grant = match (self.mode, self.cap_amount_picos) {
            (CreditReplenishmentMode::FixedGrant, None) => i128::from(self.amount_picos),
            (CreditReplenishmentMode::FixedGrant, Some(cap)) => (i128::from(cap) - balance_wide)
                .max(0)
                .min(i128::from(self.amount_picos)),
            (CreditReplenishmentMode::TopUpTo, None) => {
                (i128::from(self.amount_picos) - balance_wide).max(0)
            }
            _ => return Err(CreditError::Invalid("replenishment terms")),
        };
        let grant = i64::try_from(grant).map_err(|_| CreditError::Overflow)?;
        Ok((
            grant,
            balance.checked_add(grant).ok_or(CreditError::Overflow)?,
        ))
    }
}

/// The management input exposes no timezone. The service supplies its IANA zone.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditPlanInput {
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub grant_amount_micros: Option<i64>,
    pub cap_amount_micros: Option<i64>,
    pub target_amount_micros: Option<i64>,
}
impl CreditPlanInput {
    pub fn validate(&self, timezone: Tz) -> Result<CreditPlanRules, CreditError> {
        let micros = |v| ManagerAmountMicros::try_new(v)?.to_picos();
        let (amount, cap) = match self.mode {
            CreditReplenishmentMode::FixedGrant if self.target_amount_micros.is_none() => (
                micros(
                    self.grant_amount_micros
                        .ok_or(CreditError::Invalid("grant required"))?,
                )?,
                self.cap_amount_micros.map(micros).transpose()?,
            ),
            CreditReplenishmentMode::TopUpTo
                if self.grant_amount_micros.is_none() && self.cap_amount_micros.is_none() =>
            {
                (
                    micros(
                        self.target_amount_micros
                            .ok_or(CreditError::Invalid("target required"))?,
                    )?,
                    None,
                )
            }
            _ => return Err(CreditError::Invalid("mode-specific plan input")),
        };
        Ok(CreditPlanRules::new(
            CreditTerms::try_new(self.mode, amount, cap)?,
            self.interval,
            timezone,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditPlanRules {
    terms: CreditTerms,
    interval: CreditReplenishmentInterval,
    timezone: Tz,
}
impl CreditPlanRules {
    pub const fn new(
        terms: CreditTerms,
        interval: CreditReplenishmentInterval,
        timezone: Tz,
    ) -> Self {
        Self {
            terms,
            interval,
            timezone,
        }
    }
    pub const fn terms(&self) -> CreditTerms {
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
    pub fn window_at(&self, now: i64) -> Result<CreditCycleWindow, CreditError> {
        timestamp(now)?;
        let instant = Utc
            .timestamp_millis_opt(now)
            .single()
            .ok_or(CreditError::Invalid("calendar timestamp"))?;
        let current = cycle_containing(self.interval, self.timezone, instant)?;
        let next = next_cycle(&current)?;
        if current.scheduled_at_ms > now || next.scheduled_at_ms <= now {
            return Err(CreditError::Integrity("natural cycle boundaries"));
        }
        Ok(CreditCycleWindow {
            key: current.local_cycle_key.parse()?,
            starts_at: current.scheduled_at_ms,
            next_at: next.scheduled_at_ms,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleKey {
    interval: CreditReplenishmentInterval,
    local_start: NaiveDate,
}
impl CreditCycleKey {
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
impl fmt::Display for CreditCycleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = match self.interval {
            CreditReplenishmentInterval::Daily => "DAILY",
            CreditReplenishmentInterval::Weekly => "WEEKLY",
            CreditReplenishmentInterval::Monthly => "MONTHLY",
        };
        write!(f, "{prefix}:{}", self.local_start.format("%Y-%m-%d"))
    }
}
impl FromStr for CreditCycleKey {
    type Err = CreditError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() > 32 {
            return Err(CreditError::Invalid("cycle key"));
        }
        let (prefix, date) = s.split_once(':').ok_or(CreditError::Invalid("cycle key"))?;
        let interval = match prefix {
            "DAILY" => CreditReplenishmentInterval::Daily,
            "WEEKLY" => CreditReplenishmentInterval::Weekly,
            "MONTHLY" => CreditReplenishmentInterval::Monthly,
            _ => return Err(CreditError::Invalid("cycle key interval")),
        };
        let local_start = NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .map_err(|_| CreditError::Invalid("cycle key date"))?;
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
            return Err(CreditError::Invalid("cycle key boundary"));
        }
        Ok(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleWindow {
    pub key: CreditCycleKey,
    pub starts_at: i64,
    pub next_at: i64,
}
