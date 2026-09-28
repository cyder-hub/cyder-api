use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use thiserror::Error;

use crate::enums::{CreditReplenishmentInterval, CreditReplenishmentMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditReplenishmentTerms {
    FixedGrant {
        grant_amount_picos: i64,
        cap_amount_picos: i64,
    },
    TopUpTo {
        target_amount_picos: i64,
    },
}

impl CreditReplenishmentTerms {
    pub fn fixed_grant(
        grant_amount_picos: i64,
        cap_amount_picos: i64,
    ) -> Result<Self, CreditScheduleError> {
        if grant_amount_picos <= 0 || cap_amount_picos < grant_amount_picos {
            return Err(CreditScheduleError::InvalidTerms);
        }
        Ok(Self::FixedGrant {
            grant_amount_picos,
            cap_amount_picos,
        })
    }

    pub fn top_up_to(target_amount_picos: i64) -> Result<Self, CreditScheduleError> {
        if target_amount_picos <= 0 {
            return Err(CreditScheduleError::InvalidTerms);
        }
        Ok(Self::TopUpTo {
            target_amount_picos,
        })
    }

    pub const fn mode(self) -> CreditReplenishmentMode {
        match self {
            Self::FixedGrant { .. } => CreditReplenishmentMode::FixedGrant,
            Self::TopUpTo { .. } => CreditReplenishmentMode::TopUpTo,
        }
    }

    pub fn grant_for_balance(
        self,
        available_amount_picos: i64,
    ) -> Result<i64, CreditScheduleError> {
        match self {
            Self::FixedGrant {
                grant_amount_picos,
                cap_amount_picos,
            } => {
                let room = i128::from(cap_amount_picos)
                    .checked_sub(i128::from(available_amount_picos))
                    .ok_or(CreditScheduleError::ArithmeticOverflow)?
                    .max(0);
                i64::try_from(room.min(i128::from(grant_amount_picos)))
                    .map_err(|_| CreditScheduleError::ArithmeticOverflow)
            }
            Self::TopUpTo {
                target_amount_picos,
            } => {
                let missing = i128::from(target_amount_picos)
                    .checked_sub(i128::from(available_amount_picos))
                    .ok_or(CreditScheduleError::ArithmeticOverflow)?
                    .max(0);
                i64::try_from(missing).map_err(|_| CreditScheduleError::ArithmeticOverflow)
            }
        }
    }

    pub fn apply_to_balance(
        self,
        available_amount_picos: i64,
    ) -> Result<(i64, i64), CreditScheduleError> {
        let grant = self.grant_for_balance(available_amount_picos)?;
        let after = available_amount_picos
            .checked_add(grant)
            .ok_or(CreditScheduleError::ArithmeticOverflow)?;
        Ok((grant, after))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditCycleBoundary {
    pub interval: CreditReplenishmentInterval,
    pub timezone: &'static str,
    pub local_start: NaiveDate,
    pub local_cycle_key: String,
    pub scheduled_at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserDueCycleDecision {
    ExecuteCurrent,
    SkipToNext,
}

/// A delayed worker may settle only the current top-up cycle. Fixed grants
/// never replay an earlier calendar cycle or grant during startup recovery.
pub fn user_due_cycle_decision(
    mode: CreditReplenishmentMode,
    scheduled_at_ms: i64,
    current_cycle: &CreditCycleBoundary,
    startup_recovery: bool,
) -> UserDueCycleDecision {
    if mode == CreditReplenishmentMode::FixedGrant
        && (startup_recovery || scheduled_at_ms < current_cycle.scheduled_at_ms)
    {
        UserDueCycleDecision::SkipToNext
    } else {
        UserDueCycleDecision::ExecuteCurrent
    }
}

pub fn cycle_containing(
    interval: CreditReplenishmentInterval,
    timezone: Tz,
    instant: DateTime<Utc>,
) -> Result<CreditCycleBoundary, CreditScheduleError> {
    let local_date = instant.with_timezone(&timezone).date_naive();
    boundary_for_local_date(interval, timezone, local_date)
}

pub fn next_cycle(
    boundary: &CreditCycleBoundary,
) -> Result<CreditCycleBoundary, CreditScheduleError> {
    let timezone: Tz = boundary
        .timezone
        .parse()
        .map_err(|_| CreditScheduleError::InvalidTimezone)?;
    let next_local = match boundary.interval {
        CreditReplenishmentInterval::Daily => boundary
            .local_start
            .checked_add_signed(Duration::days(1))
            .ok_or(CreditScheduleError::ArithmeticOverflow)?,
        CreditReplenishmentInterval::Weekly => boundary
            .local_start
            .checked_add_signed(Duration::days(7))
            .ok_or(CreditScheduleError::ArithmeticOverflow)?,
        CreditReplenishmentInterval::Monthly => {
            let (year, month) = if boundary.local_start.month() == 12 {
                (
                    boundary
                        .local_start
                        .year()
                        .checked_add(1)
                        .ok_or(CreditScheduleError::ArithmeticOverflow)?,
                    1,
                )
            } else {
                (
                    boundary.local_start.year(),
                    boundary.local_start.month() + 1,
                )
            };
            NaiveDate::from_ymd_opt(year, month, 1)
                .ok_or(CreditScheduleError::ArithmeticOverflow)?
        }
    };
    boundary_for_local_date(boundary.interval, timezone, next_local)
}

fn boundary_for_local_date(
    interval: CreditReplenishmentInterval,
    timezone: Tz,
    local_date: NaiveDate,
) -> Result<CreditCycleBoundary, CreditScheduleError> {
    let local_start = match interval {
        CreditReplenishmentInterval::Daily => local_date,
        CreditReplenishmentInterval::Weekly => local_date
            .checked_sub_signed(Duration::days(i64::from(
                local_date.weekday().num_days_from_monday(),
            )))
            .ok_or(CreditScheduleError::ArithmeticOverflow)?,
        CreditReplenishmentInterval::Monthly => {
            NaiveDate::from_ymd_opt(local_date.year(), local_date.month(), 1)
                .ok_or(CreditScheduleError::ArithmeticOverflow)?
        }
    };
    let prefix = match interval {
        CreditReplenishmentInterval::Daily => "DAILY",
        CreditReplenishmentInterval::Weekly => "WEEKLY",
        CreditReplenishmentInterval::Monthly => "MONTHLY",
    };
    let local_midnight = local_start
        .and_hms_opt(0, 0, 0)
        .ok_or(CreditScheduleError::UnresolvableBoundary)?;
    let scheduled_at_ms = resolve_first_valid_instant(timezone, local_midnight)?;
    Ok(CreditCycleBoundary {
        interval,
        timezone: timezone.name(),
        local_start,
        local_cycle_key: format!("{prefix}:{}", local_start.format("%Y-%m-%d")),
        scheduled_at_ms,
    })
}

fn resolve_first_valid_instant(
    timezone: Tz,
    intended_local: NaiveDateTime,
) -> Result<i64, CreditScheduleError> {
    for offset_seconds in 0..=172_800 {
        let candidate = intended_local
            .checked_add_signed(Duration::seconds(offset_seconds))
            .ok_or(CreditScheduleError::ArithmeticOverflow)?;
        match timezone.from_local_datetime(&candidate) {
            LocalResult::Single(value) => return Ok(value.with_timezone(&Utc).timestamp_millis()),
            LocalResult::Ambiguous(left, right) => {
                return Ok(left
                    .with_timezone(&Utc)
                    .min(right.with_timezone(&Utc))
                    .timestamp_millis());
            }
            LocalResult::None => {}
        }
    }
    Err(CreditScheduleError::UnresolvableBoundary)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditScheduleError {
    #[error("replenishment terms are invalid")]
    InvalidTerms,
    #[error("credit schedule arithmetic overflow")]
    ArithmeticOverflow,
    #[error("credit schedule timezone is invalid")]
    InvalidTimezone,
    #[error("local calendar boundary cannot be mapped to a UTC instant")]
    UnresolvableBoundary,
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Weekday};

    use super::*;

    #[test]
    fn fixed_grant_and_top_up_cover_caps_noops_negative_balances_and_overflow() {
        let fixed = CreditReplenishmentTerms::fixed_grant(10, 25).unwrap();
        assert_eq!(fixed.mode(), CreditReplenishmentMode::FixedGrant);
        assert_eq!(fixed.apply_to_balance(0), Ok((10, 10)));
        assert_eq!(fixed.apply_to_balance(20), Ok((5, 25)));
        assert_eq!(fixed.apply_to_balance(25), Ok((0, 25)));
        assert_eq!(fixed.apply_to_balance(30), Ok((0, 30)));
        assert_eq!(fixed.apply_to_balance(-8), Ok((10, 2)));

        let top_up = CreditReplenishmentTerms::top_up_to(25).unwrap();
        assert_eq!(top_up.mode(), CreditReplenishmentMode::TopUpTo);
        assert_eq!(top_up.apply_to_balance(10), Ok((15, 25)));
        assert_eq!(top_up.apply_to_balance(25), Ok((0, 25)));
        assert_eq!(top_up.apply_to_balance(30), Ok((0, 30)));
        assert_eq!(top_up.apply_to_balance(-5), Ok((30, 25)));
        assert_eq!(
            CreditReplenishmentTerms::top_up_to(i64::MAX)
                .unwrap()
                .grant_for_balance(i64::MIN),
            Err(CreditScheduleError::ArithmeticOverflow)
        );

        assert_eq!(
            CreditReplenishmentTerms::fixed_grant(0, 1),
            Err(CreditScheduleError::InvalidTerms)
        );
        assert_eq!(
            CreditReplenishmentTerms::fixed_grant(2, 1),
            Err(CreditScheduleError::InvalidTerms)
        );
        assert_eq!(
            CreditReplenishmentTerms::top_up_to(0),
            Err(CreditScheduleError::InvalidTerms)
        );
    }

    #[test]
    fn utc_and_shanghai_use_readable_daily_weekly_and_monthly_keys() {
        let instant = Utc.with_ymd_and_hms(2026, 8, 26, 3, 4, 5).unwrap();
        let utc_daily =
            cycle_containing(CreditReplenishmentInterval::Daily, chrono_tz::UTC, instant).unwrap();
        assert_eq!(utc_daily.local_cycle_key, "DAILY:2026-08-26");
        assert_eq!(
            utc_daily.scheduled_at_ms,
            Utc.with_ymd_and_hms(2026, 8, 26, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        let shanghai = chrono_tz::Asia::Shanghai;
        let weekly =
            cycle_containing(CreditReplenishmentInterval::Weekly, shanghai, instant).unwrap();
        assert_eq!(weekly.local_start.weekday(), Weekday::Mon);
        assert_eq!(weekly.local_cycle_key, "WEEKLY:2026-08-24");
        assert_eq!(
            weekly.scheduled_at_ms,
            Utc.with_ymd_and_hms(2026, 8, 23, 16, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        let monthly =
            cycle_containing(CreditReplenishmentInterval::Monthly, shanghai, instant).unwrap();
        assert_eq!(monthly.local_cycle_key, "MONTHLY:2026-08-01");
        assert_eq!(monthly.local_start.day(), 1);
    }

    #[test]
    fn new_york_daily_boundaries_follow_spring_and_fall_dst_without_fixed_durations() {
        let timezone = chrono_tz::America::New_York;

        let spring = cycle_containing(
            CreditReplenishmentInterval::Daily,
            timezone,
            Utc.with_ymd_and_hms(2026, 3, 8, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let after_spring = next_cycle(&spring).unwrap();
        assert_eq!(spring.local_cycle_key, "DAILY:2026-03-08");
        assert_eq!(after_spring.local_cycle_key, "DAILY:2026-03-09");
        assert_eq!(
            after_spring.scheduled_at_ms - spring.scheduled_at_ms,
            23 * 60 * 60 * 1_000
        );

        let fall = cycle_containing(
            CreditReplenishmentInterval::Daily,
            timezone,
            Utc.with_ymd_and_hms(2026, 11, 1, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let after_fall = next_cycle(&fall).unwrap();
        assert_eq!(fall.local_cycle_key, "DAILY:2026-11-01");
        assert_eq!(after_fall.local_cycle_key, "DAILY:2026-11-02");
        assert_eq!(
            after_fall.scheduled_at_ms - fall.scheduled_at_ms,
            25 * 60 * 60 * 1_000
        );
    }

    #[test]
    fn new_york_weekly_and_monthly_boundaries_cross_dst_as_local_calendar_periods() {
        let timezone = chrono_tz::America::New_York;
        let spring_week = cycle_containing(
            CreditReplenishmentInterval::Weekly,
            timezone,
            Utc.with_ymd_and_hms(2026, 3, 2, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let after_spring_week = next_cycle(&spring_week).unwrap();
        assert_eq!(spring_week.local_cycle_key, "WEEKLY:2026-03-02");
        assert_eq!(after_spring_week.local_cycle_key, "WEEKLY:2026-03-09");
        assert_eq!(
            after_spring_week.scheduled_at_ms - spring_week.scheduled_at_ms,
            167 * 60 * 60 * 1_000
        );

        let fall_week = cycle_containing(
            CreditReplenishmentInterval::Weekly,
            timezone,
            Utc.with_ymd_and_hms(2026, 10, 26, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let after_fall_week = next_cycle(&fall_week).unwrap();
        assert_eq!(fall_week.local_cycle_key, "WEEKLY:2026-10-26");
        assert_eq!(after_fall_week.local_cycle_key, "WEEKLY:2026-11-02");
        assert_eq!(
            after_fall_week.scheduled_at_ms - fall_week.scheduled_at_ms,
            169 * 60 * 60 * 1_000
        );

        let march = cycle_containing(
            CreditReplenishmentInterval::Monthly,
            timezone,
            Utc.with_ymd_and_hms(2026, 3, 15, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let april = next_cycle(&march).unwrap();
        assert_eq!(march.local_cycle_key, "MONTHLY:2026-03-01");
        assert_eq!(april.local_cycle_key, "MONTHLY:2026-04-01");
        assert_eq!(
            april.scheduled_at_ms - march.scheduled_at_ms,
            743 * 60 * 60 * 1_000
        );

        let november = cycle_containing(
            CreditReplenishmentInterval::Monthly,
            timezone,
            Utc.with_ymd_and_hms(2026, 11, 15, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let december = next_cycle(&november).unwrap();
        assert_eq!(november.local_cycle_key, "MONTHLY:2026-11-01");
        assert_eq!(december.local_cycle_key, "MONTHLY:2026-12-01");
        assert_eq!(
            december.scheduled_at_ms - november.scheduled_at_ms,
            721 * 60 * 60 * 1_000
        );
    }

    #[test]
    fn user_recovery_skips_fixed_grants_and_keeps_only_current_top_up() {
        let boundary = cycle_containing(
            CreditReplenishmentInterval::Daily,
            chrono_tz::America::New_York,
            Utc.with_ymd_and_hms(2026, 3, 9, 12, 0, 0).unwrap(),
        )
        .unwrap();
        let yesterday = boundary.scheduled_at_ms - 23 * 60 * 60 * 1_000;
        assert_eq!(
            user_due_cycle_decision(
                CreditReplenishmentMode::FixedGrant,
                yesterday,
                &boundary,
                false
            ),
            UserDueCycleDecision::SkipToNext
        );
        assert_eq!(
            user_due_cycle_decision(
                CreditReplenishmentMode::FixedGrant,
                boundary.scheduled_at_ms,
                &boundary,
                true
            ),
            UserDueCycleDecision::SkipToNext
        );
        assert_eq!(
            user_due_cycle_decision(
                CreditReplenishmentMode::FixedGrant,
                boundary.scheduled_at_ms,
                &boundary,
                false
            ),
            UserDueCycleDecision::ExecuteCurrent
        );
        assert_eq!(
            user_due_cycle_decision(CreditReplenishmentMode::TopUpTo, yesterday, &boundary, true),
            UserDueCycleDecision::ExecuteCurrent
        );
    }
}
