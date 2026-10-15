//! Current lifecycle rules. Historical V2 wire/canonical remain unchanged.
use super::rate_card::v2::{PricingAdjustmentV2, RateCardV2Error};
impl PricingAdjustmentV2 {
    pub fn validate_current_create(&self) -> Result<(), RateCardV2Error> {
        self.validate()?;
        if self.stopped_at.is_some() {
            return Err(RateCardV2Error::InvalidAdjustment);
        }
        Ok(())
    }
    pub fn plan_stop_at(&self, now: i64) -> Result<Self, RateCardV2Error> {
        self.validate()?;
        if now < 0 || self.stopped_at.is_some() || now < self.starts_at || now >= self.ends_at {
            return Err(RateCardV2Error::InvalidAdjustment);
        }
        let mut stopped = self.clone();
        stopped.stopped_at = Some(now);
        Ok(stopped)
    }
    pub fn validate_future_delete(
        &self,
        now: i64,
        has_cost_references: bool,
    ) -> Result<(), RateCardV2Error> {
        self.validate()?;
        if now < 0 || now >= self.starts_at || self.stopped_at.is_some() || has_cost_references {
            return Err(RateCardV2Error::InvalidAdjustment);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn adjustment() -> PricingAdjustmentV2 {
        PricingAdjustmentV2 {
            id: 1,
            model_id: 2,
            name: "Adjustment".into(),
            description: None,
            factor_ppm: 500_000,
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
        for factor in [0, 10_000_000] {
            let mut x = a.clone();
            x.factor_ppm = factor;
            x.validate_current_create().unwrap();
        }
        for factor in [-1, 10_000_001] {
            let mut x = a.clone();
            x.factor_ppm = factor;
            assert!(x.validate_current_create().is_err());
        }
    }
    #[test]
    fn same_millisecond_stop_preserves_frozen_request_pricing() {
        use crate::cost::{
            accounting::AccountingMode,
            rating::{
                v4::FrozenPricingAdjustmentV2,
                v6::tests::usage,
                v7::{
                    FrozenComponentPricingV2, RatingContextV6, rate_cost_fact_v7, tests::context,
                },
            },
        };
        let original = context(AccountingMode::WalletAndCost, 101);
        let at = original.pricing_at();
        let mut component = original.components()[0].clone();
        let adjustment = PricingAdjustmentV2 {
            model_id: component.identity.model_id,
            starts_at: at,
            ends_at: at + 100,
            created_at: at - 1,
            ..adjustment()
        };
        let FrozenComponentPricingV2::Ready(price) = &mut component.pricing else {
            panic!("ready price fixture")
        };
        price.adjustment = Some(
            FrozenPricingAdjustmentV2::try_new(
                adjustment.id,
                adjustment.model_id,
                adjustment.factor_ppm,
            )
            .unwrap(),
        );
        let frozen = RatingContextV6::try_new(
            original.request_id(),
            at,
            original.account_currency().cloned(),
            vec![component],
        )
        .unwrap();
        let observed = usage(Some(7), Some(3));
        let cost = rate_cost_fact_v7(&observed, &frozen).unwrap();
        let stopped = adjustment.plan_stop_at(at).unwrap();
        assert_eq!(stopped.stopped_at, Some(at));
        assert_eq!(
            (stopped.starts_at, stopped.ends_at, stopped.factor_ppm),
            (
                adjustment.starts_at,
                adjustment.ends_at,
                adjustment.factor_ppm
            )
        );
        assert_eq!(rate_cost_fact_v7(&observed, &frozen).unwrap(), cost);
        assert_eq!(cost.components()[0].adjusted_amount_picos, Some(4));
    }
    #[test]
    fn zero_adjustment_does_not_make_unknown_usage_known_or_free() {
        use crate::cost::{
            accounting::AccountingMode,
            rating::{
                v4::FrozenPricingAdjustmentV2,
                v6::tests::usage,
                v7::{
                    FrozenComponentPricingV2, RatingContextV6, rate_cost_fact_v7, tests::context,
                },
            },
        };
        for factor in [0, 10_000_000] {
            let existing = context(AccountingMode::CostOnly, 101);
            let mut component = existing.components()[0].clone();
            let FrozenComponentPricingV2::Ready(price) = &mut component.pricing else {
                panic!()
            };
            price.adjustment = Some(
                FrozenPricingAdjustmentV2::try_new(90, component.identity.model_id, factor)
                    .unwrap(),
            );
            let ctx = RatingContextV6::try_new(
                existing.request_id(),
                existing.pricing_at(),
                None,
                vec![component],
            )
            .unwrap();
            let unknown = rate_cost_fact_v7(&usage(None, Some(0)), &ctx).unwrap();
            assert!(unknown.components()[0].adjusted_amount_picos.is_none());
            let known = rate_cost_fact_v7(&usage(Some(7), Some(3)), &ctx).unwrap();
            assert_eq!(
                known.components()[0].adjusted_amount_picos,
                Some(if factor == 0 { 0 } else { 70 })
            );
        }
    }
}
