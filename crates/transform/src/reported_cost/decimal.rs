//! Exact parsing for provider-reported USD JSON number scalars.

use cyder_domain::cost::rating::ReportedUsdAmount;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReportedCostScalarError {
    InvalidType,
    InvalidNumber,
    Negative,
    PrecisionExceeded,
    Overflow,
    TooLong,
}

impl ReportedCostScalarError {
    pub(crate) const fn error_code(self) -> &'static str {
        match self {
            Self::InvalidType => "INVALID_COST_TYPE",
            Self::InvalidNumber => "INVALID_COST_NUMBER",
            Self::Negative => "NEGATIVE_COST",
            Self::PrecisionExceeded => "COST_PRECISION_EXCEEDED",
            Self::Overflow => "COST_OVERFLOW",
            Self::TooLong => "COST_SCALAR_TOO_LONG",
        }
    }
}

pub(crate) fn parse_json_number_picos(
    raw: &str,
) -> Result<ReportedUsdAmount, ReportedCostScalarError> {
    if raw.chars().count() > cyder_domain::cost::rating::MAX_REPORTED_COST_RAW_SCALAR_CHARS {
        return Err(ReportedCostScalarError::TooLong);
    }
    if raw.starts_with('-') {
        return Err(ReportedCostScalarError::Negative);
    }
    if !raw.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return Err(ReportedCostScalarError::InvalidType);
    }

    let (mantissa, exponent) = match raw.find(['e', 'E']) {
        Some(index) => {
            let exponent = raw[index + 1..]
                .parse::<i32>()
                .map_err(|_| ReportedCostScalarError::Overflow)?;
            (&raw[..index], exponent)
        }
        None => (raw, 0),
    };
    let (whole, fractional) = mantissa
        .split_once('.')
        .map_or((mantissa, ""), |parts| parts);
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fractional.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(ReportedCostScalarError::InvalidNumber);
    }

    let mut digits = format!("{whole}{fractional}");
    let first_nonzero = digits
        .bytes()
        .position(|byte| byte != b'0')
        .unwrap_or(digits.len());
    digits.drain(..first_nonzero);
    if digits.is_empty() {
        return ReportedUsdAmount::from_picos(0)
            .map_err(|_| ReportedCostScalarError::InvalidNumber);
    }

    let mut scale = i32::try_from(fractional.len())
        .map_err(|_| ReportedCostScalarError::Overflow)?
        .checked_sub(exponent)
        .ok_or(ReportedCostScalarError::Overflow)?;
    while digits.ends_with('0') {
        digits.pop();
        scale = scale
            .checked_sub(1)
            .ok_or(ReportedCostScalarError::Overflow)?;
    }
    if scale > 12 {
        return Err(ReportedCostScalarError::PrecisionExceeded);
    }

    let power = 12_i32
        .checked_sub(scale)
        .ok_or(ReportedCostScalarError::Overflow)?;
    let power = u32::try_from(power).map_err(|_| ReportedCostScalarError::PrecisionExceeded)?;
    if power > 38 {
        return Err(ReportedCostScalarError::Overflow);
    }
    let coefficient = digits
        .parse::<i128>()
        .map_err(|_| ReportedCostScalarError::Overflow)?;
    let multiplier = 10_i128
        .checked_pow(power)
        .ok_or(ReportedCostScalarError::Overflow)?;
    let picos = coefficient
        .checked_mul(multiplier)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(ReportedCostScalarError::Overflow)?;
    ReportedUsdAmount::from_picos(picos).map_err(|_| ReportedCostScalarError::Overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_number_parser_is_exact_and_never_uses_floating_point() {
        for (raw, expected_picos, canonical) in [
            ("0", 0, "0"),
            ("1.2300", 1_230_000_000_000, "1.23"),
            ("1e-12", 1, "0.000000000001"),
            ("100e-14", 1, "0.000000000001"),
            ("9.223372036854775807e6", i64::MAX, "9223372.036854775807"),
        ] {
            let amount = parse_json_number_picos(raw).unwrap();
            assert_eq!(amount.amount_picos(), expected_picos, "{raw}");
            assert_eq!(amount.as_decimal_string(), canonical, "{raw}");
        }
        for (raw, error) in [
            ("-0", ReportedCostScalarError::Negative),
            ("\"1\"", ReportedCostScalarError::InvalidType),
            ("1e-13", ReportedCostScalarError::PrecisionExceeded),
            ("9223372.036854775808", ReportedCostScalarError::Overflow),
            ("1e999", ReportedCostScalarError::Overflow),
        ] {
            assert_eq!(parse_json_number_picos(raw), Err(error), "{raw}");
        }
        assert_eq!(
            parse_json_number_picos(&"1".repeat(129)),
            Err(ReportedCostScalarError::TooLong)
        );
    }
}
