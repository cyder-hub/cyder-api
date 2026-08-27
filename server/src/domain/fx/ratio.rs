use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use crate::domain::cost::checked_divide_half_up;

/// Exact positive rational rate defined as `quote / base`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct FxRatio {
    numerator: i64,
    denominator: i64,
}

impl FxRatio {
    pub fn try_new(numerator: i64, denominator: i64) -> Result<Self, FxRatioError> {
        if numerator <= 0 || denominator <= 0 {
            return Err(FxRatioError::NonPositiveRate);
        }
        let divisor = gcd(numerator, denominator);
        Ok(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    pub const fn numerator(self) -> i64 {
        self.numerator
    }

    pub const fn denominator(self) -> i64 {
        self.denominator
    }

    pub const fn same_currency() -> Self {
        Self {
            numerator: 1,
            denominator: 1,
        }
    }

    pub fn inverse(self) -> Self {
        Self {
            numerator: self.denominator,
            denominator: self.numerator,
        }
    }

    pub fn checked_multiply(self, other: Self) -> Result<Self, FxRatioError> {
        // Cross-cancel before multiplication so representable normalized results
        // are not rejected merely because an intermediate i64 product is large.
        let left_cross = gcd(self.numerator, other.denominator);
        let right_cross = gcd(other.numerator, self.denominator);
        let left_numerator = self.numerator / left_cross;
        let right_denominator = other.denominator / left_cross;
        let right_numerator = other.numerator / right_cross;
        let left_denominator = self.denominator / right_cross;
        let numerator = i128::from(left_numerator)
            .checked_mul(i128::from(right_numerator))
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(FxRatioError::ArithmeticOverflow)?;
        let denominator = i128::from(left_denominator)
            .checked_mul(i128::from(right_denominator))
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(FxRatioError::ArithmeticOverflow)?;
        Self::try_new(numerator, denominator)
    }

    pub fn checked_divide(self, divisor: Self) -> Result<Self, FxRatioError> {
        self.checked_multiply(divisor.inverse())
    }

    /// Convert non-negative source-currency picos into quote-currency picos.
    /// The exact rational is rounded half-up exactly once at this final boundary.
    pub fn convert_picos(self, source_amount_picos: i64) -> Result<i64, FxRatioError> {
        if source_amount_picos < 0 {
            return Err(FxRatioError::NegativeAmount);
        }
        let numerator = i128::from(source_amount_picos)
            .checked_mul(i128::from(self.numerator))
            .ok_or(FxRatioError::ArithmeticOverflow)?;
        checked_divide_half_up(numerator, i128::from(self.denominator))
            .and_then(|value| i64::try_from(value).ok())
            .ok_or(FxRatioError::ArithmeticOverflow)
    }
}

impl<'de> Deserialize<'de> for FxRatio {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawRatio {
            numerator: i64,
            denominator: i64,
        }

        let raw = RawRatio::deserialize(deserializer)?;
        Self::try_new(raw.numerator, raw.denominator).map_err(de::Error::custom)
    }
}

/// Given `source/common` and `target/common`, derive the exact
/// `target/source` ratio without rounding either leg.
pub fn triangulate_common_base(
    source_per_common: FxRatio,
    target_per_common: FxRatio,
) -> Result<FxRatio, FxRatioError> {
    target_per_common.checked_divide(source_per_common)
}

fn gcd(left: i64, right: i64) -> i64 {
    let mut left = left;
    let mut right = right;
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxRatioError {
    #[error("FX numerator and denominator must both be positive i64 values")]
    NonPositiveRate,
    #[error("FX conversion only accepts non-negative source cost")]
    NegativeAmount,
    #[error("FX ratio or converted pico amount exceeds the supported integer range")]
    ArithmeticOverflow,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios_are_positive_gcd_normalized_and_serde_cannot_bypass_validation() {
        assert_eq!(FxRatio::try_new(14, 6), FxRatio::try_new(7, 3));
        assert_eq!(FxRatio::try_new(0, 1), Err(FxRatioError::NonPositiveRate));
        assert_eq!(FxRatio::try_new(1, 0), Err(FxRatioError::NonPositiveRate));
        assert_eq!(FxRatio::try_new(-1, 1), Err(FxRatioError::NonPositiveRate));
        assert_eq!(FxRatio::try_new(1, -1), Err(FxRatioError::NonPositiveRate));
        assert!(serde_json::from_str::<FxRatio>(r#"{"numerator":0,"denominator":1}"#).is_err());

        let ratio = FxRatio::try_new(7, 3).unwrap();
        assert_eq!(
            serde_json::from_str::<FxRatio>(&serde_json::to_string(&ratio).unwrap()).unwrap(),
            ratio
        );
    }

    #[test]
    fn direct_inverse_and_same_currency_convert_with_one_final_half_up_rounding() {
        let cny_per_usd = FxRatio::try_new(7, 1).unwrap();
        assert_eq!(cny_per_usd.convert_picos(3), Ok(21));
        assert_eq!(cny_per_usd.inverse().convert_picos(21), Ok(3));
        assert_eq!(FxRatio::same_currency().convert_picos(123), Ok(123));

        let half = FxRatio::try_new(1, 2).unwrap();
        assert_eq!(half.convert_picos(1), Ok(1));
        assert_eq!(half.convert_picos(2), Ok(1));
        assert_eq!(half.convert_picos(3), Ok(2));
    }

    #[test]
    fn ecb_eur_legs_triangulate_without_rounding_the_intermediate_currency() {
        // 1 EUR = 5/4 USD and 35/4 CNY, therefore 1 USD = 7 CNY.
        let usd_per_eur = FxRatio::try_new(5, 4).unwrap();
        let cny_per_eur = FxRatio::try_new(35, 4).unwrap();
        let cny_per_usd = triangulate_common_base(usd_per_eur, cny_per_eur).unwrap();
        assert_eq!(cny_per_usd, FxRatio::try_new(7, 1).unwrap());
        assert_eq!(cny_per_usd.convert_picos(11), Ok(77));
        assert_eq!(cny_per_usd.inverse().convert_picos(77), Ok(11));
    }

    #[test]
    fn ratio_and_conversion_extremes_fail_closed_instead_of_clamping() {
        let maximum = FxRatio::try_new(i64::MAX, 1).unwrap();
        assert_eq!(
            maximum.convert_picos(i64::MAX),
            Err(FxRatioError::ArithmeticOverflow)
        );
        assert_eq!(maximum.convert_picos(-1), Err(FxRatioError::NegativeAmount));
        assert_eq!(
            maximum.checked_multiply(maximum),
            Err(FxRatioError::ArithmeticOverflow)
        );

        // Cross-cancellation keeps an otherwise large intermediate exact.
        assert_eq!(
            FxRatio::try_new(i64::MAX, 2)
                .unwrap()
                .checked_multiply(FxRatio::try_new(2, i64::MAX).unwrap()),
            Ok(FxRatio::same_currency())
        );
    }
}
