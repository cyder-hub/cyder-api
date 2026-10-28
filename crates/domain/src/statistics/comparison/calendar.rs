use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone,
};
use chrono_tz::Tz;

use super::{ComparisonAdjustments, StatisticsTimeError, StatisticsTimezone};

fn choose(result: LocalResult<DateTime<Tz>>, preferred: i32) -> Option<(i64, bool)> {
    match result {
        LocalResult::Single(value) => Some((value.timestamp_millis(), false)),
        LocalResult::Ambiguous(a, b) => {
            let chosen = [a, b]
                .into_iter()
                .find(|v| v.offset().fix().local_minus_utc() == preferred)
                .map_or(a.timestamp_millis().min(b.timestamp_millis()), |v| {
                    v.timestamp_millis()
                });
            Some((chosen, true))
        }
        LocalResult::None => None,
    }
}

pub(in crate::statistics) fn infer_local(
    timezone: StatisticsTimezone,
    local: NaiveDateTime,
    preferred: i32,
) -> Result<(i64, ComparisonAdjustments), StatisticsTimeError> {
    let tz = timezone.timezone();
    if let Some((value, ambiguous)) = choose(tz.from_local_datetime(&local), preferred) {
        return Ok((
            value,
            ComparisonAdjustments {
                ambiguous_offset_resolved: ambiguous,
                ..Default::default()
            },
        ));
    }
    // Bounded search includes complete skipped calendar days, as in Apia.
    // Search determines the offset jump; shift by that jump, not to the first
    // valid minute, preserving seconds/milliseconds and local progress.
    let mut before = None;
    let mut after = None;
    for minutes in 1..=3 * 24 * 60 {
        if before.is_none() {
            let prior = local
                .checked_sub_signed(Duration::minutes(minutes))
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            before = match tz.from_local_datetime(&prior) {
                LocalResult::Single(v) => Some(v.offset().fix().local_minus_utc()),
                LocalResult::Ambiguous(a, b) => {
                    Some(if a > b { a } else { b }.offset().fix().local_minus_utc())
                }
                LocalResult::None => None,
            };
        }
        if after.is_none() {
            let next = local
                .checked_add_signed(Duration::minutes(minutes))
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            after = match tz.from_local_datetime(&next) {
                LocalResult::Single(v) => Some(v.offset().fix().local_minus_utc()),
                LocalResult::Ambiguous(a, b) => {
                    Some(if a < b { a } else { b }.offset().fix().local_minus_utc())
                }
                LocalResult::None => None,
            };
        }
        if let (Some(before), Some(after)) = (before, after) {
            let gap = after - before;
            if gap <= 0 {
                return Err(StatisticsTimeError::InvalidBounds);
            }
            let shifted = local
                .checked_add_signed(Duration::seconds(i64::from(gap)))
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            let (value, ambiguous) = choose(tz.from_local_datetime(&shifted), preferred)
                .ok_or(StatisticsTimeError::InvalidBounds)?;
            return Ok((
                value,
                ComparisonAdjustments {
                    nonexistent_time_shifted: true,
                    ambiguous_offset_resolved: ambiguous,
                    ..Default::default()
                },
            ));
        }
    }
    Err(StatisticsTimeError::InvalidBounds)
}

fn previous_month_first(date: NaiveDate) -> Result<NaiveDate, StatisticsTimeError> {
    let (year, month) = if date.month() == 1 {
        (date.year() - 1, 12)
    } else {
        (date.year(), date.month() - 1)
    };
    NaiveDate::from_ymd_opt(year, month, 1).ok_or(StatisticsTimeError::InvalidBounds)
}

pub(in crate::statistics) fn previous_month_bounds(
    timezone: StatisticsTimezone,
    start: DateTime<Tz>,
    end: DateTime<Tz>,
    adjustments: &mut ComparisonAdjustments,
) -> Result<(i64, i64), StatisticsTimeError> {
    let first = previous_month_first(start.date_naive())?;
    let (previous_start, flags) = infer_local(
        timezone,
        first
            .and_hms_opt(0, 0, 0)
            .ok_or(StatisticsTimeError::InvalidBounds)?,
        start.offset().fix().local_minus_utc(),
    )?;
    adjustments.include(flags);
    let current_first = start.date_naive();
    let previous_end = if end.naive_local().date() > current_first && end.day() == 1 {
        // A completed LastMonth has an exclusive first-of-next-month end.
        start.timestamp_millis()
    } else if let Some(date) = NaiveDate::from_ymd_opt(first.year(), first.month(), end.day()) {
        let local = date.and_time(end.naive_local().time());
        let (value, flags) = infer_local(timezone, local, end.offset().fix().local_minus_utc())?;
        adjustments.include(flags);
        if value > start.timestamp_millis() {
            adjustments.end_clamped_to_period = true;
            start.timestamp_millis()
        } else {
            value
        }
    } else {
        adjustments.end_clamped_to_period = true;
        start.timestamp_millis()
    };
    Ok((previous_start, previous_end))
}
