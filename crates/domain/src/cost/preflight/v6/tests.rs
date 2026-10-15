use super::*;
use crate::{
    cost::{
        accounting::AccountingMode,
        rate_card::v2::{PriceSelectionError, PriceSelectorV2},
        rating::{
            v4::FrozenFxConversionV2,
            v7::{RatingContextV6, tests::context},
        },
    },
    usage::v2::{IMAGE_OUTPUT_FINAL, TOKEN_INPUT_STANDARD},
};
fn credit() -> FrozenCreditAdmissionV2 {
    FrozenCreditAdmissionV2 {
        account_id: 70,
        api_key_id: 50,
        currency: crate::cost::rating::v6::tests::currency(),
        status: CreditAccountStatus::Open,
        revision: 2,
        available_amount_picos: 100,
        verified_at: 0,
    }
}
#[test]
fn current_credit_wallet_identity_and_positive_balance_are_required() {
    let c = context(AccountingMode::WalletOnly, 101);
    assert_eq!(
        FrozenDispatchPricingV6::try_new(c.clone(), None, None, &[]),
        Err(DispatchPricingAdmissionError::InvalidCredit)
    );
    let mut zero = credit();
    zero.available_amount_picos = 0;
    assert_eq!(
        FrozenDispatchPricingV6::try_new(c.clone(), Some(zero), None, &[]),
        Err(DispatchPricingAdmissionError::CreditExhausted)
    );
    let f = FrozenDispatchPricingV6::try_new(c, Some(credit()), None, &[]).unwrap();
    assert!(f.rating.is_dispatch_ready());
    assert!(!f.requires_refresh(f.rating.pricing_at()));
    assert!(f.requires_refresh(f.rating.pricing_at() - 1));
    assert_eq!(
        FrozenDispatchPricingV6::try_new(
            context(AccountingMode::CostOnly, 101),
            Some(credit()),
            None,
            &[]
        ),
        Err(DispatchPricingAdmissionError::InvalidCredit)
    );
}
#[test]
fn missing_known_price_rejects_wallet_but_freezes_non_wallet_failure() {
    let fact = KnownDispatchPriceFactV3 {
        component_id: 1,
        selector: PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        },
        tier_basis_quantity: None,
        image_spec: None,
    };
    for mode in AccountingMode::ALL {
        let r = FrozenDispatchPricingV6::try_new(
            context(mode, 101),
            mode.requires_wallet().then(credit),
            None,
            std::slice::from_ref(&fact),
        );
        if mode.requires_wallet() {
            assert_eq!(
                r,
                Err(DispatchPricingAdmissionError::KnownPriceUnavailable(
                    PriceSelectionError::MissingPrice
                ))
            );
        } else {
            let r = r.unwrap();
            let FrozenComponentPricingV2::Ready(p) = &r.rating.components()[0].pricing else {
                panic!()
            };
            assert_eq!(p.dispatch_price_issues.len(), 1);
            assert_eq!(p.dispatch_price_issues[0].fact, fact);
            assert!(r.rating.is_dispatch_ready());
        }
    }
}
#[test]
fn known_facts_and_refresh_boundaries_use_real_current_graph() {
    let c = context(AccountingMode::CostOnly, 101);
    let at = c.pricing_at();
    assert_eq!(
        FrozenDispatchPricingV6::try_new(c.clone(), None, Some(at), &[]),
        Err(DispatchPricingAdmissionError::InvalidBoundary)
    );
    let f = KnownDispatchPriceFactV3 {
        component_id: 1,
        selector: PriceSelectorV2::Usage {
            key: TOKEN_INPUT_STANDARD,
        },
        tier_basis_quantity: Some(100),
        image_spec: None,
    };
    assert_eq!(
        FrozenDispatchPricingV6::try_new(c.clone(), None, None, &[f.clone(), f.clone()]),
        Err(DispatchPricingAdmissionError::InvalidKnownFact)
    );
    let r = FrozenDispatchPricingV6::try_new(c, None, Some(at + 1), &[f.clone()]).unwrap();
    assert_eq!(r.known_facts(), &[f]);
    assert!(!r.requires_refresh(at));
    assert!(r.requires_refresh(at + 1));
}
