use std::{fmt, str::FromStr};

use rust_decimal::Decimal;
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
