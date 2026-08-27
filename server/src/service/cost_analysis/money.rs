use crate::domain::cost::{
    MoneyOutputError, average_picos_to_json_safe_micros, picos_to_json_safe_micros,
    relative_difference_ppm,
};

/// Exact aggregate accumulator. It never rounds or saturates; callers receive
/// an explicit error before any partial Manager response can be formed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckedPicoAccumulator(i128);

impl CheckedPicoAccumulator {
    pub const fn new() -> Self {
        Self(0)
    }

    pub fn add(&mut self, amount_picos: i64) -> Result<(), MoneyOutputError> {
        self.add_i128(i128::from(amount_picos))
    }

    pub fn add_i128(&mut self, amount_picos: i128) -> Result<(), MoneyOutputError> {
        self.0 = self
            .0
            .checked_add(amount_picos)
            .ok_or(MoneyOutputError::ArithmeticOverflow)?;
        Ok(())
    }

    pub const fn total_picos(self) -> i128 {
        self.0
    }

    pub fn finalize_micros(self) -> Result<i64, MoneyOutputError> {
        picos_to_json_safe_micros(self.0)
    }

    pub fn average_micros(self, count: u64) -> Result<Option<i64>, MoneyOutputError> {
        if count == 0 {
            return Ok(None);
        }
        average_picos_to_json_safe_micros(self.0, i128::from(count)).map(Some)
    }
}

pub fn finalize_relative_difference_ppm(
    local: CheckedPicoAccumulator,
    reported: CheckedPicoAccumulator,
) -> Result<Option<i64>, MoneyOutputError> {
    relative_difference_ppm(local.total_picos(), reported.total_picos())
}

#[cfg(test)]
mod tests {
    use crate::domain::cost::{JSON_SAFE_INTEGER_MAX, PICOS_PER_MICRO};

    use super::*;

    #[test]
    fn checked_accumulator_rejects_i128_overflow_without_saturation() {
        let mut accumulator = CheckedPicoAccumulator::new();
        accumulator.add_i128(i128::MAX).unwrap();
        assert_eq!(
            accumulator.add(1),
            Err(MoneyOutputError::ArithmeticOverflow)
        );
        assert_eq!(accumulator.total_picos(), i128::MAX);
    }

    #[test]
    fn cost_analysis_money_contract_handles_i128_boundaries_and_safe_integer_output() {
        assert_eq!(CheckedPicoAccumulator::new().finalize_micros(), Ok(0));
        let safe = CheckedPicoAccumulator(i128::from(JSON_SAFE_INTEGER_MAX) * PICOS_PER_MICRO);
        assert_eq!(safe.finalize_micros(), Ok(JSON_SAFE_INTEGER_MAX));
        assert_eq!(
            CheckedPicoAccumulator(i128::MAX).finalize_micros(),
            Err(MoneyOutputError::JsonSafeIntegerExceeded)
        );
        assert_eq!(
            CheckedPicoAccumulator(i128::MIN).finalize_micros(),
            Err(MoneyOutputError::JsonSafeIntegerExceeded)
        );
        assert_eq!(
            CheckedPicoAccumulator(500_000).average_micros(1),
            Ok(Some(1))
        );
        assert_eq!(
            CheckedPicoAccumulator(-500_000).average_micros(1),
            Ok(Some(-1))
        );
        assert_eq!(CheckedPicoAccumulator::new().average_micros(0), Ok(None));
    }

    #[test]
    fn comparison_keeps_zero_local_distinct_from_a_zero_difference() {
        assert_eq!(
            finalize_relative_difference_ppm(CheckedPicoAccumulator(0), CheckedPicoAccumulator(0)),
            Ok(None)
        );
        assert_eq!(
            finalize_relative_difference_ppm(
                CheckedPicoAccumulator(10),
                CheckedPicoAccumulator(10)
            ),
            Ok(Some(0))
        );
        assert_eq!(
            finalize_relative_difference_ppm(CheckedPicoAccumulator(3), CheckedPicoAccumulator(2)),
            Ok(Some(-333_333))
        );
    }
}
