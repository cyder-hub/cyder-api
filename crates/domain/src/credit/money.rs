use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cost::PICOS_PER_MICRO;

/// One whole account-currency unit expressed in picos (`10^-12`).
pub const PICOS_PER_UNIT: i128 = 1_000_000_000_000;

/// Formats signed persisted picos as a canonical, non-exponential decimal.
///
/// The output has at most twelve fractional digits, keeps every persisted
/// pico, trims insignificant trailing zeroes, and never passes through a
/// floating-point representation.
pub fn format_picos_decimal(amount_picos: i64) -> String {
    let amount = i128::from(amount_picos);
    let negative = amount < 0;
    let magnitude = amount.abs();
    let whole = magnitude / PICOS_PER_UNIT;
    let remainder = magnitude % PICOS_PER_UNIT;
    let sign = if negative { "-" } else { "" };
    if remainder == 0 {
        return format!("{sign}{whole}");
    }

    let fraction = format!("{remainder:012}");
    let fraction = fraction.trim_end_matches('0');
    format!("{sign}{whole}.{fraction}")
}

/// Largest non-negative Manager input that can be converted to signed i64
/// picos without truncation.
pub const MAX_MANAGER_AMOUNT_MICROS: i64 = 9_223_372_036_854;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ManagerAmountMicros(i64);

impl ManagerAmountMicros {
    pub fn try_new(value: i64) -> Result<Self, CreditAmountError> {
        if !(0..=MAX_MANAGER_AMOUNT_MICROS).contains(&value) {
            return Err(CreditAmountError::ManagerMicrosOutOfRange);
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }

    pub fn to_picos(self) -> Result<i64, CreditAmountError> {
        i128::from(self.0)
            .checked_mul(PICOS_PER_MICRO)
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(CreditAmountError::ArithmeticOverflow)
    }

    pub fn try_from_picos(value: i64) -> Result<Self, CreditAmountError> {
        let picos_per_micro = i64::try_from(PICOS_PER_MICRO).expect("picos-per-micro fits i64");
        if value < 0 || value % picos_per_micro != 0 {
            return Err(CreditAmountError::ManagerPicosNotExactMicros);
        }
        Self::try_new(value / picos_per_micro)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditAdjustmentOperation {
    Add,
    Deduct,
    SetTo,
}

impl CreditAdjustmentOperation {
    pub const ALL: [Self; 3] = [Self::Add, Self::Deduct, Self::SetTo];

    pub fn apply(
        self,
        current_amount_picos: i64,
        amount: ManagerAmountMicros,
    ) -> Result<CreditAdjustmentOutcome, CreditAmountError> {
        let amount_picos = amount.to_picos()?;
        let delta_picos = match self {
            Self::Add if amount_picos > 0 => amount_picos,
            Self::Deduct if amount_picos > 0 => amount_picos
                .checked_neg()
                .ok_or(CreditAmountError::ArithmeticOverflow)?,
            Self::SetTo => i128::from(amount_picos)
                .checked_sub(i128::from(current_amount_picos))
                .and_then(|value| i64::try_from(value).ok())
                .ok_or(CreditAmountError::ArithmeticOverflow)?,
            Self::Add | Self::Deduct => return Err(CreditAmountError::PositiveAmountRequired),
        };
        let resulting_amount_picos = current_amount_picos
            .checked_add(delta_picos)
            .ok_or(CreditAmountError::ArithmeticOverflow)?;
        Ok(CreditAdjustmentOutcome {
            delta_picos,
            resulting_amount_picos,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreditAdjustmentOutcome {
    pub delta_picos: i64,
    pub resulting_amount_picos: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditAmountError {
    #[error("manager amount_micros is outside the supported non-negative i64-pico range")]
    ManagerMicrosOutOfRange,
    #[error("manager requested amount_picos must be non-negative whole micros")]
    ManagerPicosNotExactMicros,
    #[error("ADD and DEDUCT require a positive manager amount")]
    PositiveAmountRequired,
    #[error("credit arithmetic overflow")]
    ArithmeticOverflow,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_micros_round_trip_exactly_to_i64_picos_at_the_fixed_bound() {
        assert_eq!(ManagerAmountMicros::try_new(0).unwrap().to_picos(), Ok(0));
        assert_eq!(
            ManagerAmountMicros::try_from_picos(2_000_000)
                .unwrap()
                .get(),
            2
        );
        assert_eq!(
            ManagerAmountMicros::try_from_picos(1),
            Err(CreditAmountError::ManagerPicosNotExactMicros)
        );
        assert_eq!(
            ManagerAmountMicros::try_new(MAX_MANAGER_AMOUNT_MICROS)
                .unwrap()
                .to_picos(),
            Ok(9_223_372_036_854_000_000)
        );
        assert_eq!(
            ManagerAmountMicros::try_new(-1),
            Err(CreditAmountError::ManagerMicrosOutOfRange)
        );
        assert_eq!(
            ManagerAmountMicros::try_new(MAX_MANAGER_AMOUNT_MICROS + 1),
            Err(CreditAmountError::ManagerMicrosOutOfRange)
        );
    }

    #[test]
    fn persisted_picos_format_as_exact_canonical_decimals() {
        assert_eq!(format_picos_decimal(0), "0");
        assert_eq!(format_picos_decimal(1), "0.000000000001");
        assert_eq!(format_picos_decimal(-1), "-0.000000000001");
        assert_eq!(format_picos_decimal(29_050_000_000_000), "29.05");
        assert_eq!(format_picos_decimal(1_000_000_000_000), "1");
        assert_eq!(format_picos_decimal(i64::MAX), "9223372.036854775807");
        assert_eq!(format_picos_decimal(i64::MIN), "-9223372.036854775808");
    }

    #[test]
    fn add_deduct_and_set_to_own_the_delta_sign_and_detect_overflow() {
        let one = ManagerAmountMicros::try_new(1).unwrap();
        assert_eq!(
            CreditAdjustmentOperation::Add.apply(2_000_000, one),
            Ok(CreditAdjustmentOutcome {
                delta_picos: 1_000_000,
                resulting_amount_picos: 3_000_000,
            })
        );
        assert_eq!(
            CreditAdjustmentOperation::Deduct.apply(2_000_000, one),
            Ok(CreditAdjustmentOutcome {
                delta_picos: -1_000_000,
                resulting_amount_picos: 1_000_000,
            })
        );
        assert_eq!(
            CreditAdjustmentOperation::SetTo.apply(-2_000_000, one),
            Ok(CreditAdjustmentOutcome {
                delta_picos: 3_000_000,
                resulting_amount_picos: 1_000_000,
            })
        );
        assert_eq!(
            CreditAdjustmentOperation::SetTo.apply(0, ManagerAmountMicros::try_new(0).unwrap()),
            Ok(CreditAdjustmentOutcome {
                delta_picos: 0,
                resulting_amount_picos: 0,
            })
        );
        assert_eq!(
            CreditAdjustmentOperation::Add.apply(i64::MAX, one),
            Err(CreditAmountError::ArithmeticOverflow)
        );
        for operation in [
            CreditAdjustmentOperation::Add,
            CreditAdjustmentOperation::Deduct,
        ] {
            assert_eq!(
                operation.apply(0, ManagerAmountMicros::try_new(0).unwrap()),
                Err(CreditAmountError::PositiveAmountRequired)
            );
        }
    }
}
