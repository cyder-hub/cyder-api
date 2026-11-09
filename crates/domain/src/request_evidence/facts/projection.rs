use super::*;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SavedPriceAmounts {
    pub subtotal_before_picos: Option<String>,
    pub subtotal_after_picos: Option<Nonnegative>,
}

/// Reconstruct one owner's amounts from saved prices, with its one rounding
/// boundary. No Rate Card selection or current configuration is involved.
pub fn saved_price_amounts(
    usage: &[BillingUsage],
    images: &[BillingImage],
    request_charge: Option<&RequestCharge>,
    status: PricingStatus,
    adjustment_factor_permille: Option<u32>,
) -> Result<SavedPriceAmounts, EvidenceError> {
    if adjustment_factor_permille.is_some_and(|factor| factor > 1_000_000) {
        return Err(invalid(
            "adjustment_factor_permille",
            "outside permitted range",
        ));
    }
    if matches!(status, PricingStatus::Unrated | PricingStatus::RatingFailed) {
        return Ok(SavedPriceAmounts {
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
    let after = crate::cost::price_calculation::apply_pricing_adjustment(
        sum,
        i64::from(adjustment_factor_permille.unwrap_or(1_000)),
    )
    .map_err(|_| invalid("subtotal", "adjusted amount overflow"))?;
    if status == PricingStatus::NotBillable && sum != 0 {
        return Err(invalid(
            "subtotal",
            "nonparticipating owner has priced contributions",
        ));
    }
    Ok(SavedPriceAmounts {
        subtotal_before_picos: Some(sum.to_string()),
        subtotal_after_picos: Some(Nonnegative::try_new(after)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn charge(amount: i64) -> RequestCharge {
        RequestCharge {
            unit_amount_picos: Nonnegative::try_new(amount).unwrap(),
            amount_picos: Nonnegative::try_new(amount).unwrap(),
            issues: vec![],
        }
    }
    fn image(amount: i64) -> BillingImage {
        serde_json::from_value(serde_json::json!({"result_id":"saved-image","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":true,"price":{"unit_amount_picos":amount.to_string(),"amount_picos":amount.to_string()}})).unwrap()
    }
    #[test]
    fn saved_subtotal_rounds_once_and_preserves_wide_sum_unknown_and_known_zero() {
        let result = saved_price_amounts(
            &[],
            &[image(1)],
            Some(&charge(2)),
            PricingStatus::PartiallyRated,
            Some(500),
        )
        .unwrap();
        assert_eq!(result.subtotal_before_picos.as_deref(), Some("3"));
        assert_eq!(result.subtotal_after_picos.unwrap().get(), 2);
        let result = saved_price_amounts(
            &[],
            &[image(i64::MAX)],
            Some(&charge(i64::MAX)),
            PricingStatus::Rated,
            Some(500),
        )
        .unwrap();
        assert_eq!(
            result.subtotal_before_picos.as_deref(),
            Some("18446744073709551614")
        );
        assert_eq!(result.subtotal_after_picos.unwrap().get(), i64::MAX);
        for status in [PricingStatus::Unrated, PricingStatus::RatingFailed] {
            assert_eq!(
                saved_price_amounts(&[], &[], None, status, None)
                    .unwrap()
                    .subtotal_after_picos,
                None
            );
        }
        assert_eq!(
            saved_price_amounts(&[], &[], None, PricingStatus::Rated, None)
                .unwrap()
                .subtotal_after_picos
                .unwrap()
                .get(),
            0
        );
        assert!(
            saved_price_amounts(
                &[],
                &[image(i64::MAX)],
                Some(&charge(1)),
                PricingStatus::Rated,
                None
            )
            .is_err()
        );
        assert!(
            saved_price_amounts(&[], &[], Some(&charge(1)), PricingStatus::NotBillable, None)
                .is_err()
        );
    }
}
