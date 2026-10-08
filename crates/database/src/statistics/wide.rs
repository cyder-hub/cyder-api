//! Exact nonnegative integer storage and SQL aggregation. Each stored limb is
//! 16 bits; SUM may exceed 16 bits before checked reconstruction into u128.

pub(super) fn sum_limbs<const N: usize>(limbs: [i64; N]) -> Result<u128, &'static str> {
    limbs
        .into_iter()
        .enumerate()
        .try_fold(0_u128, |sum, (index, limb)| {
            let limb = u128::try_from(limb).map_err(|_| "negative aggregate limb")?;
            let shift = u32::try_from(index * 16).map_err(|_| "aggregate overflow")?;
            let factor = 1_u128.checked_shl(shift).ok_or("aggregate overflow")?;
            let value = limb.checked_mul(factor).ok_or("aggregate overflow")?;
            sum.checked_add(value).ok_or("aggregate overflow")
        })
}

pub(super) fn limbs(value: u128) -> [i64; 8] {
    std::array::from_fn(|index| ((value >> (index * 16)) & 65_535) as i64)
}

/// Add/subtract one exact value in a rollup upsert. SQL operands are bounded
/// stored limbs, so no intermediate arithmetic reaches signed BIGINT overflow.
/// The highest limb is deliberately unmasked: its CHECK rejects under/overflow.
pub(super) fn update_columns(table: &str, prefix: &str, subtract: bool) -> [String; 8] {
    let mut carry = "0".to_string();
    std::array::from_fn(|index| {
        let column = format!("{prefix}_{index}");
        let value = if subtract {
            format!("({table}.{column}-EXCLUDED.{column}-{carry})")
        } else {
            format!("({table}.{column}+EXCLUDED.{column}+{carry})")
        };
        let assignment = if index == 7 {
            format!("{column}={value}")
        } else {
            format!("{column}=({value} & 65535)")
        };
        carry = if subtract {
            format!("CASE WHEN {value}<0 THEN 1 ELSE 0 END")
        } else {
            format!("({value}/65536)")
        };
        assignment
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_reconstruction_accepts_sum_carries_and_rejects_overflow() {
        for value in [
            0,
            65_535,
            65_536,
            i64::MAX as u128,
            2 * i64::MAX as u128,
            u128::MAX,
        ] {
            assert_eq!(sum_limbs(limbs(value)).unwrap(), value);
        }
        assert_eq!(sum_limbs([65_536, 0, 0, 0]).unwrap(), 65_536);
        assert_eq!(sum_limbs([-1, 0, 0, 0]), Err("negative aggregate limb"));
        assert_eq!(
            sum_limbs([
                65_535, 65_535, 65_535, 65_535, 65_535, 65_535, 65_535, 65_536
            ]),
            Err("aggregate overflow")
        );
    }
}
