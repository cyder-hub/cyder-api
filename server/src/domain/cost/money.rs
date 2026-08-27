use thiserror::Error;

/// R7 money facts are stored in picos (`10^-12`) while aggregate Manager
/// responses cross the JSON boundary in micros (`10^-6`).
pub const PICOS_PER_MICRO: i128 = 1_000_000;
pub const JSON_SAFE_INTEGER_MAX: i64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MoneyOutputError {
    #[error("money arithmetic overflow")]
    ArithmeticOverflow,
    #[error("money output exceeds the JSON safe integer range")]
    JsonSafeIntegerExceeded,
    #[error("money division requires a positive denominator")]
    InvalidDenominator,
}

/// Divide an exact signed integer numerator by a positive denominator using
/// half-up magnitude rounding. A tie therefore rounds away from zero for both
/// positive and negative values. No absolute value of the full numerator is
/// taken, so `i128::MIN` remains supported.
pub fn checked_divide_half_up(numerator: i128, denominator: i128) -> Option<i128> {
    if denominator <= 0 {
        return None;
    }
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let remainder_magnitude = remainder.checked_abs()?;
    let half_ceiling = denominator / 2 + denominator % 2;
    if remainder_magnitude < half_ceiling {
        return Some(quotient);
    }
    quotient.checked_add(if numerator.is_negative() { -1 } else { 1 })
}

/// Convert an exact aggregate pico value once at the response boundary.
pub fn picos_to_json_safe_micros(amount_picos: i128) -> Result<i64, MoneyOutputError> {
    let rounded = checked_divide_half_up(amount_picos, PICOS_PER_MICRO)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let amount_micros =
        i64::try_from(rounded).map_err(|_| MoneyOutputError::JsonSafeIntegerExceeded)?;
    if amount_micros.unsigned_abs() > JSON_SAFE_INTEGER_MAX as u64 {
        return Err(MoneyOutputError::JsonSafeIntegerExceeded);
    }
    Ok(amount_micros)
}

/// Divide a pico aggregate by a positive count and convert it once to micros.
pub fn average_picos_to_json_safe_micros(
    amount_picos: i128,
    count: i128,
) -> Result<i64, MoneyOutputError> {
    if count <= 0 {
        return Err(MoneyOutputError::InvalidDenominator);
    }
    let denominator = count
        .checked_mul(PICOS_PER_MICRO)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let rounded = checked_divide_half_up(amount_picos, denominator)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let amount_micros =
        i64::try_from(rounded).map_err(|_| MoneyOutputError::JsonSafeIntegerExceeded)?;
    if amount_micros.unsigned_abs() > JSON_SAFE_INTEGER_MAX as u64 {
        return Err(MoneyOutputError::JsonSafeIntegerExceeded);
    }
    Ok(amount_micros)
}

/// Signed reported-vs-local relative difference in parts per million. A zero
/// local total has no meaningful denominator and is represented as unknown.
pub fn relative_difference_ppm(
    local_amount_picos: i128,
    reported_amount_picos: i128,
) -> Result<Option<i64>, MoneyOutputError> {
    if local_amount_picos == 0 {
        return Ok(None);
    }
    if local_amount_picos < 0 || reported_amount_picos < 0 {
        return Err(MoneyOutputError::InvalidDenominator);
    }
    let difference = reported_amount_picos
        .checked_sub(local_amount_picos)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let numerator = difference
        .checked_mul(1_000_000)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let rounded = checked_divide_half_up(numerator, local_amount_picos)
        .ok_or(MoneyOutputError::ArithmeticOverflow)?;
    let ppm = i64::try_from(rounded).map_err(|_| MoneyOutputError::ArithmeticOverflow)?;
    Ok(Some(ppm))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_half_up_rounds_ties_away_from_zero_and_handles_extremes() {
        assert_eq!(checked_divide_half_up(4, 10), Some(0));
        assert_eq!(checked_divide_half_up(5, 10), Some(1));
        assert_eq!(checked_divide_half_up(6, 10), Some(1));
        assert_eq!(checked_divide_half_up(-4, 10), Some(0));
        assert_eq!(checked_divide_half_up(-5, 10), Some(-1));
        assert_eq!(checked_divide_half_up(-6, 10), Some(-1));
        assert_eq!(checked_divide_half_up(i128::MAX - 1, i128::MAX), Some(1));
        assert_eq!(checked_divide_half_up(i128::MIN, i128::MAX), Some(-1));
        assert_eq!(checked_divide_half_up(1, 0), None);
    }

    #[test]
    fn pico_conversion_preserves_explicit_zero_and_rejects_unsafe_json_values() {
        assert_eq!(picos_to_json_safe_micros(0), Ok(0));
        assert_eq!(picos_to_json_safe_micros(499_999), Ok(0));
        assert_eq!(picos_to_json_safe_micros(500_000), Ok(1));
        assert_eq!(picos_to_json_safe_micros(-500_000), Ok(-1));
        assert_eq!(
            picos_to_json_safe_micros(i128::from(JSON_SAFE_INTEGER_MAX) * PICOS_PER_MICRO),
            Ok(JSON_SAFE_INTEGER_MAX)
        );
        assert_eq!(
            picos_to_json_safe_micros((i128::from(JSON_SAFE_INTEGER_MAX) + 1) * PICOS_PER_MICRO),
            Err(MoneyOutputError::JsonSafeIntegerExceeded)
        );
        assert_eq!(
            picos_to_json_safe_micros(i128::MAX),
            Err(MoneyOutputError::JsonSafeIntegerExceeded)
        );
        assert_eq!(
            picos_to_json_safe_micros(i128::MIN),
            Err(MoneyOutputError::JsonSafeIntegerExceeded)
        );
    }

    #[test]
    fn average_and_relative_difference_round_only_at_the_output_boundary() {
        assert_eq!(average_picos_to_json_safe_micros(3_000_000, 2), Ok(2));
        assert_eq!(
            average_picos_to_json_safe_micros(1, 0),
            Err(MoneyOutputError::InvalidDenominator)
        );
        assert_eq!(relative_difference_ppm(0, 0), Ok(None));
        assert_eq!(relative_difference_ppm(10, 15), Ok(Some(500_000)));
        assert_eq!(relative_difference_ppm(10, 5), Ok(Some(-500_000)));
    }
}
