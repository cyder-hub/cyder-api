//! Exact line and owner rounding; prices remain in original-currency picos.
use super::RatingError;
use crate::cost::checked_divide_half_up;
pub(super) fn calculate_line_amount(
    unit_amount_picos: i64,
    quantity: u64,
    pricing_quantity: i64,
) -> Result<i64, RatingError> {
    if unit_amount_picos < 0 || pricing_quantity <= 0 || quantity > i64::MAX as u64 {
        return Err(RatingError::ArithmeticOverflow);
    }
    let numerator = i128::from(unit_amount_picos)
        .checked_mul(i128::from(quantity))
        .ok_or(RatingError::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, i128::from(pricing_quantity))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingError::ArithmeticOverflow)
}

pub fn apply_pricing_adjustment(
    amount_picos: impl Into<i128>,
    factor_permille: i64,
) -> Result<i64, RatingError> {
    let amount_picos = amount_picos.into();
    if amount_picos < 0 || !(0..=1_000_000).contains(&factor_permille) {
        return Err(RatingError::ArithmeticOverflow);
    }
    let numerator = amount_picos
        .checked_mul(i128::from(factor_permille))
        .ok_or(RatingError::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, 1_000)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingError::ArithmeticOverflow)
}
