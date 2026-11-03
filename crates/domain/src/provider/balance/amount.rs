use std::{fmt, str::FromStr};

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProviderBalanceAmount(Decimal);

impl ProviderBalanceAmount {
    pub const ZERO: Self = Self(Decimal::ZERO);

    pub const fn from_decimal(value: Decimal) -> Self {
        Self(value)
    }

    pub fn parse(value: &str) -> Result<Self, ProviderBalanceAmountError> {
        if value.is_empty() || value.trim() != value {
            return Err(ProviderBalanceAmountError::InvalidDecimal);
        }
        parse_decimal(value)
            .map(Self)
            .ok_or(ProviderBalanceAmountError::InvalidDecimal)
    }

    /// Parse a finite decimal without rounding its coefficient or scale.
    pub fn parse_exact(value: &str) -> Result<Self, ProviderBalanceAmountError> {
        let invalid = || ProviderBalanceAmountError::InvalidDecimal;
        if value.is_empty() || value.len() > 64 * 1024 || value.trim() != value {
            return Err(invalid());
        }
        let (mantissa, exponent) = match value.find(['e', 'E']) {
            Some(index) => (
                &value[..index],
                value[index + 1..].parse::<i32>().map_err(|_| invalid())?,
            ),
            None => (value, 0),
        };
        let (negative, mantissa) = match mantissa.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, mantissa.strip_prefix('+').unwrap_or(mantissa)),
        };
        let mut digits = String::with_capacity(mantissa.len());
        let mut fractional = 0_i64;
        let mut dot = false;
        for byte in mantissa.bytes() {
            match byte {
                b'0'..=b'9' => {
                    digits.push(char::from(byte));
                    if dot {
                        fractional += 1;
                    }
                }
                b'.' if !dot => dot = true,
                _ => return Err(invalid()),
            }
        }
        if digits.is_empty() {
            return Err(invalid());
        }
        let significant = digits.trim_start_matches('0');
        if significant.is_empty() {
            return Ok(Self::ZERO);
        }
        let mut digits = significant.to_owned();
        let mut scale = fractional - i64::from(exponent);
        while scale > 0 && digits.ends_with('0') {
            digits.pop();
            scale -= 1;
        }
        if scale > 28 || scale < -29 || digits.len() > 29 {
            return Err(invalid());
        }
        if scale < 0 {
            let zeros = usize::try_from(-scale).map_err(|_| invalid())?;
            if digits.len() + zeros > 29 {
                return Err(invalid());
            }
            digits.extend(std::iter::repeat_n('0', zeros));
            scale = 0;
        }
        let coefficient = digits.parse::<u128>().map_err(|_| invalid())?;
        if coefficient > (1_u128 << 96) - 1 {
            return Err(invalid());
        }
        let coefficient = i128::try_from(coefficient).map_err(|_| invalid())?;
        let scale = u32::try_from(scale).map_err(|_| invalid())?;
        Ok(Self(Decimal::from_i128_with_scale(
            if negative { -coefficient } else { coefficient },
            scale,
        )))
    }

    pub const fn as_decimal(self) -> Decimal {
        self.0
    }

    pub fn checked_add(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or(ProviderBalanceAmountError::ArithmeticOverflow)
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        self.0
            .checked_sub(other.0)
            .map(Self)
            .ok_or(ProviderBalanceAmountError::ArithmeticOverflow)
    }

    pub fn checked_add_exact(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        self.checked_sum_exact(other, false)
    }

    pub fn checked_sub_exact(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        self.checked_sum_exact(other, true)
    }

    fn checked_sum_exact(
        self,
        other: Self,
        subtract: bool,
    ) -> Result<Self, ProviderBalanceAmountError> {
        let overflow = || ProviderBalanceAmountError::ArithmeticOverflow;
        let left = self.0.normalize();
        let right = other.0.normalize();
        let mut scale = left.scale().max(right.scale());
        let left = left
            .mantissa()
            .checked_mul(10_i128.pow(scale - left.scale()))
            .ok_or_else(overflow)?;
        let right = right
            .mantissa()
            .checked_mul(10_i128.pow(scale - right.scale()))
            .ok_or_else(overflow)?;
        let mut coefficient = if subtract {
            left.checked_sub(right)
        } else {
            left.checked_add(right)
        }
        .ok_or_else(overflow)?;
        while scale > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            scale -= 1;
        }
        if coefficient.unsigned_abs() > (1_u128 << 96) - 1 {
            return Err(overflow());
        }
        Ok(Self(Decimal::from_i128_with_scale(coefficient, scale)))
    }

    pub fn checked_mul(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        self.0
            .checked_mul(other.0)
            .map(Self)
            .ok_or(ProviderBalanceAmountError::ArithmeticOverflow)
    }

    pub fn checked_div(self, other: Self) -> Result<Self, ProviderBalanceAmountError> {
        if other.0.is_zero() {
            return Err(ProviderBalanceAmountError::DivisionByZero);
        }
        self.0
            .checked_div(other.0)
            .map(Self)
            .ok_or(ProviderBalanceAmountError::ArithmeticOverflow)
    }

    pub fn normalized_string(self) -> String {
        if self.0.is_zero() {
            "0".to_string()
        } else {
            self.0.normalize().to_string()
        }
    }
}

impl fmt::Display for ProviderBalanceAmount {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.normalized_string())
    }
}

impl Serialize for ProviderBalanceAmount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.normalized_string())
    }
}

impl<'de> Deserialize<'de> for ProviderBalanceAmount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse_exact(&String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ProviderBalanceAmountError {
    #[error("balance value is not a supported finite decimal")]
    InvalidDecimal,
    #[error("balance arithmetic overflow")]
    ArithmeticOverflow,
    #[error("balance division by zero")]
    DivisionByZero,
}

pub(crate) fn parse_decimal(value: &str) -> Option<Decimal> {
    Decimal::from_str(value)
        .ok()
        .or_else(|| Decimal::from_scientific(value).ok())
}
