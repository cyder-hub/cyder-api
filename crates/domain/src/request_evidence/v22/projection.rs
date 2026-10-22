use super::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SavedPriceAmountsV22 {
    pub subtotal_before_picos: Option<String>,
    pub subtotal_after_picos: Option<NonnegativeV22>,
}

/// Reconstruct one owner's amounts from saved prices, with its one rounding
/// boundary. No Rate Card selection or current configuration is involved.
pub fn saved_price_amounts_v22(
    usage: &[UsageV22],
    images: &[ImageV22],
    request_charge: Option<&RequestChargeV22>,
    status: PricingStatusV22,
    adjustment_factor_ppm: Option<u32>,
) -> Result<SavedPriceAmountsV22, EvidenceV22Error> {
    if adjustment_factor_ppm.is_some_and(|factor| factor > 10_000_000) {
        return Err(invalid("adjustment_factor_ppm", "outside permitted range"));
    }
    if matches!(
        status,
        PricingStatusV22::Unrated | PricingStatusV22::RatingFailed
    ) {
        return Ok(SavedPriceAmountsV22 {
            subtotal_before_picos: None,
            subtotal_after_picos: None,
        });
    }
    let mut amounts = usage
        .iter()
        .filter_map(|q| q.price.as_ref().map(|p| p.amount_picos))
        .chain(
            images
                .iter()
                .filter_map(|i| i.price.as_ref().map(|p| p.amount_picos)),
        )
        .chain(request_charge.map(|p| p.amount_picos));
    let sum = amounts
        .try_fold(0_i128, |sum, amount| {
            sum.checked_add(i128::from(amount.get()))
        })
        .ok_or_else(|| invalid("subtotal", "sum overflow"))?;
    let after = sum
        .checked_mul(i128::from(adjustment_factor_ppm.unwrap_or(1_000_000)))
        .and_then(|n| crate::cost::checked_divide_half_up(n, 1_000_000))
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(|| invalid("subtotal", "adjusted amount overflow"))?;
    if status == PricingStatusV22::NotBillable && sum != 0 {
        return Err(invalid(
            "subtotal",
            "nonparticipating owner has priced contributions",
        ));
    }
    Ok(SavedPriceAmountsV22 {
        subtotal_before_picos: Some(sum.to_string()),
        subtotal_after_picos: Some(NonnegativeV22::try_new(after)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn charge(amount: i64) -> RequestChargeV22 {
        RequestChargeV22 {
            unit_amount_picos: NonnegativeV22::try_new(amount).unwrap(),
            amount_picos: NonnegativeV22::try_new(amount).unwrap(),
            issues: vec![],
        }
    }
    fn image(amount: i64) -> ImageV22 {
        serde_json::from_value(serde_json::json!({"result_id":"saved-image","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":true,"price":{"unit_amount_picos":amount.to_string(),"amount_picos":amount.to_string()}})).unwrap()
    }
    #[test]
    fn saved_subtotal_rounds_once_and_preserves_wide_sum_unknown_and_known_zero() {
        let result = saved_price_amounts_v22(
            &[],
            &[image(1)],
            Some(&charge(2)),
            PricingStatusV22::PartiallyRated,
            Some(500_000),
        )
        .unwrap();
        assert_eq!(result.subtotal_before_picos.as_deref(), Some("3"));
        assert_eq!(result.subtotal_after_picos.unwrap().get(), 2);
        let result = saved_price_amounts_v22(
            &[],
            &[image(i64::MAX)],
            Some(&charge(i64::MAX)),
            PricingStatusV22::Rated,
            Some(500_000),
        )
        .unwrap();
        assert_eq!(
            result.subtotal_before_picos.as_deref(),
            Some("18446744073709551614")
        );
        assert_eq!(result.subtotal_after_picos.unwrap().get(), i64::MAX);
        for status in [PricingStatusV22::Unrated, PricingStatusV22::RatingFailed] {
            assert_eq!(
                saved_price_amounts_v22(&[], &[], None, status, None)
                    .unwrap()
                    .subtotal_after_picos,
                None
            );
        }
        assert_eq!(
            saved_price_amounts_v22(&[], &[], None, PricingStatusV22::Rated, None)
                .unwrap()
                .subtotal_after_picos
                .unwrap()
                .get(),
            0
        );
        assert!(
            saved_price_amounts_v22(
                &[],
                &[image(i64::MAX)],
                Some(&charge(1)),
                PricingStatusV22::Rated,
                None
            )
            .is_err()
        );
        assert!(
            saved_price_amounts_v22(
                &[],
                &[],
                Some(&charge(1)),
                PricingStatusV22::NotBillable,
                None
            )
            .is_err()
        );
    }
}
