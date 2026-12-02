//! Model-owned adjustment lifecycle.
use crate::cost::rate_card::PriceDefinitionError;
use serde::{Deserialize, Serialize};
pub const MAX_ADJUSTMENT_FACTOR_PERMILLE: i64 = 1_000_000;
pub const ADJUSTMENT_FACTOR_ONE: i64 = 1_000;

/// Parse a multiplier without floating point or rounding excess precision.
pub fn parse_multiplier_to_permille(value: &str) -> Result<i64, PriceDefinitionError> {
    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
        Some(_) => return Err(PriceDefinitionError::InvalidAdjustment),
        None => (value, ""),
    };
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 3
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(PriceDefinitionError::InvalidAdjustment);
    }
    let factor = whole
        .parse::<i64>()
        .ok()
        .and_then(|n| n.checked_mul(ADJUSTMENT_FACTOR_ONE))
        .and_then(|n| {
            let part = if fraction.is_empty() {
                0
            } else {
                fraction.parse::<i64>().ok()?
            };
            n.checked_add(part * 10_i64.pow(3 - fraction.len() as u32))
        })
        .filter(|n| (0..=MAX_ADJUSTMENT_FACTOR_PERMILLE).contains(n));
    factor.ok_or(PriceDefinitionError::InvalidAdjustment)
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingAdjustment {
    pub id: i64,
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_permille: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
    pub created_at: i64,
}

impl PricingAdjustment {
    pub fn validate(&self) -> Result<(), PriceDefinitionError> {
        if self.id <= 0
            || self.model_id <= 0
            || self.name.trim().is_empty()
            || self.name.trim() != self.name
            || self.name.len() > 120
            || self.name.chars().any(char::is_control)
            || self.description.as_ref().is_some_and(|description| {
                description.len() > 1_000 || description.chars().any(char::is_control)
            })
            || !(0..=MAX_ADJUSTMENT_FACTOR_PERMILLE).contains(&self.factor_permille)
            || self.created_at < 0
            || self.starts_at < self.created_at
            || self.ends_at <= self.starts_at
            || self
                .stopped_at
                .is_some_and(|stopped| stopped < self.starts_at || stopped >= self.ends_at)
        {
            Err(PriceDefinitionError::InvalidAdjustment)
        } else {
            Ok(())
        }
    }
}

pub fn validate_pricing_adjustments(
    adjustments: &[PricingAdjustment],
) -> Result<(), PriceDefinitionError> {
    for adjustment in adjustments {
        adjustment.validate()?;
    }
    for (index, current) in adjustments.iter().enumerate() {
        if adjustments[..index].iter().any(|previous| {
            previous.model_id == current.model_id
                && current.starts_at < previous.stopped_at.unwrap_or(previous.ends_at)
                && previous.starts_at < current.stopped_at.unwrap_or(current.ends_at)
        }) {
            return Err(PriceDefinitionError::InvalidAdjustment);
        }
    }
    Ok(())
}

impl PricingAdjustment {
    pub fn validate_current_create(&self) -> Result<(), PriceDefinitionError> {
        self.validate()?;
        if self.stopped_at.is_some() {
            return Err(PriceDefinitionError::InvalidAdjustment);
        }
        Ok(())
    }
    pub fn plan_stop_at(&self, now: i64) -> Result<Self, PriceDefinitionError> {
        self.validate()?;
        if now < 0 || self.stopped_at.is_some() || now < self.starts_at || now >= self.ends_at {
            return Err(PriceDefinitionError::InvalidAdjustment);
        }
        let mut stopped = self.clone();
        stopped.stopped_at = Some(now);
        Ok(stopped)
    }
    pub fn validate_future_delete(
        &self,
        now: i64,
        has_cost_references: bool,
    ) -> Result<(), PriceDefinitionError> {
        self.validate()?;
        if now < 0 || now >= self.starts_at || self.stopped_at.is_some() || has_cost_references {
            return Err(PriceDefinitionError::InvalidAdjustment);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn adjustment() -> PricingAdjustment {
        PricingAdjustment {
            id: 1,
            model_id: 2,
            name: "Adjustment".into(),
            description: None,
            factor_permille: 500,
            starts_at: 100,
            ends_at: 200,
            stopped_at: None,
            created_at: 90,
        }
    }
    #[test]
    fn current_stop_is_one_way_and_half_open() {
        let a = adjustment();
        for at in [-1, 99, 200, 201] {
            assert!(a.plan_stop_at(at).is_err());
        }
        for at in [100, 150, 199] {
            let stopped = a.plan_stop_at(at).unwrap();
            assert_eq!(stopped.stopped_at, Some(at));
            assert_eq!((stopped.starts_at, stopped.ends_at), (100, 200));
            assert!(stopped.plan_stop_at(at).is_err());
            assert!(stopped.validate_current_create().is_err());
        }
    }
    #[test]
    fn current_create_and_future_delete_validate_actual_time_and_references() {
        let a = adjustment();
        assert!(a.validate_current_create().is_ok());
        assert!(a.validate_future_delete(99, false).is_ok());
        for (at, refs) in [(-1, false), (99, true), (100, false), (200, false)] {
            assert!(a.validate_future_delete(at, refs).is_err());
        }
        for factor in [0, 1_000_000] {
            let mut x = a.clone();
            x.factor_permille = factor;
            x.validate_current_create().unwrap();
        }
        for factor in [-1, 1_000_001] {
            let mut x = a.clone();
            x.factor_permille = factor;
            assert!(x.validate_current_create().is_err());
        }
    }

    #[test]
    fn multipliers_use_exact_thousandths_and_reject_excess_precision() {
        for (input, factor) in [
            ("0", 0),
            ("0.001", 1),
            ("0.5", 500),
            ("1", 1000),
            ("1.001", 1001),
            ("10", 10000),
            ("1000", 1000000),
            ("1000.000", 1000000),
        ] {
            assert_eq!(parse_multiplier_to_permille(input), Ok(factor), "{input}");
        }
        for input in [
            "",
            "-1",
            "+1",
            "1e0",
            "1.0001",
            "0.0000",
            "1000.001",
            "1.",
            ".5",
            " 1",
            "1 ",
            "1..0",
            "NaN",
            "9223372036854775807",
        ] {
            assert!(parse_multiplier_to_permille(input).is_err(), "{input}");
        }
    }

    #[test]
    fn coefficient_boundaries_and_owner_sum_round_once_without_narrowing_first() {
        use crate::cost::price_calculation::apply_pricing_adjustment;
        for (amount, factor, expected) in [
            (1_i128, 500, 1),
            (100, 900, 90),
            (1, 1, 0),
            (500, 1, 1),
            (1, 1000, 1),
            (1, 1000000, 1000),
            (i64::MAX as i128, 0, 0),
            (i64::MAX as i128, 1000, i64::MAX),
            (i64::MAX as i128 + 1, 500, 4_611_686_018_427_387_904),
        ] {
            assert_eq!(apply_pricing_adjustment(amount, factor), Ok(expected));
        }
        for (amount, factor) in [
            (-1_i128, 1000),
            (1, -1),
            (1, 1000001),
            (i64::MAX as i128, 1001),
        ] {
            assert!(apply_pricing_adjustment(amount, factor).is_err());
        }
    }
}
