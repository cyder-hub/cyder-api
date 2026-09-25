use super::*;
use crate::{
    cost::{
        accounting::AccountingMode,
        rate_card::v2::{PriceSelectionError, PriceSelectorV2},
        rating::{
            v4::{CostFactStatusV4, FrozenFxConversionV2},
            v6::{CostIssueV6, rate_cost_fact_v6, tests as fixture},
        },
    },
    usage::v2::TOKEN_INPUT_STANDARD,
};

fn credit() -> FrozenCreditAdmissionV2 {
    FrozenCreditAdmissionV2 {
        account_id: 1,
        api_key_id: 2,
        currency: fixture::currency(),
        status: CreditAccountStatus::Open,
        revision: 0,
        available_amount_picos: 100,
        verified_at: fixture::PRICING_AT,
    }
}

fn rating(mode: AccountingMode) -> RatingContextV5 {
    let mut component = fixture::component(mode);
    component.wallet_fx = mode
        .requires_wallet()
        .then(|| FrozenFxConversionV2::identity(fixture::currency()));
    RatingContextV5::try_new(
        fixture::REQUEST_ID,
        fixture::PRICING_AT,
        mode.requires_wallet().then(fixture::currency),
        vec![component],
    )
    .unwrap()
}

fn missing_price_fact() -> KnownDispatchPriceFactV3 {
    KnownDispatchPriceFactV3 {
        component_id: 1,
        selector: PriceSelectorV2::RequestCount,
        tier_basis_quantity: None,
        image_spec: None,
    }
}

#[test]
fn four_modes_keep_identical_valuation_with_credit_only_for_wallet_modes() {
    for mode in AccountingMode::ALL {
        let fact = KnownDispatchPriceFactV3 {
            selector: PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            ..missing_price_fact()
        };
        let snapshot = FrozenDispatchPricingV5::try_new(
            rating(mode),
            mode.requires_wallet().then(credit),
            Some(fixture::PRICING_AT + 100),
            &[fact],
        )
        .unwrap();
        assert_eq!(snapshot.credit.is_some(), mode.requires_wallet());
        assert_eq!(snapshot.known_facts().len(), 1);
        assert!(!snapshot.requires_refresh(fixture::PRICING_AT + 99));
        assert!(snapshot.requires_refresh(fixture::PRICING_AT + 100));
        assert!(snapshot.requires_refresh(fixture::PRICING_AT - 1));
        let cost = rate_cost_fact_v6(&fixture::usage(Some(10), Some(0)), &snapshot.rating).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::Rated);
        assert_eq!(cost.components()[0].adjusted_amount_picos, Some(10));
    }
}

#[test]
fn non_wallet_known_price_failure_retains_card_partial_amount_and_typed_evidence() {
    for mode in [AccountingMode::CostOnly, AccountingMode::ValuationOnly] {
        let before = rating(mode);
        let snapshot =
            FrozenDispatchPricingV5::try_new(before.clone(), None, None, &[missing_price_fact()])
                .unwrap();
        assert_ne!(
            before.fingerprint().unwrap(),
            snapshot.rating.fingerprint().unwrap()
        );
        assert!(snapshot.rating.is_dispatch_ready());
        let cost = rate_cost_fact_v6(&fixture::usage(Some(10), Some(0)), &snapshot.rating).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::PartiallyRated);
        assert_eq!(cost.components()[0].adjusted_amount_picos, Some(10));
        assert_eq!(cost.components()[0].rate_card_id, Some(100));
        assert!(
            matches!(&cost.issues()[0],CostIssueV6::KnownDispatchPriceUnavailable(issue) if issue.reason==PriceSelectionError::MissingPrice)
        );
        let mut components = snapshot.rating.components().to_vec();
        let FrozenComponentPricingV1::Ready(price) = &mut components[0].pricing else {
            panic!()
        };
        price.dispatch_price_issues[0].reason = PriceSelectionError::UnmatchedSpec;
        assert!(
            RatingContextV5::try_new(fixture::REQUEST_ID, fixture::PRICING_AT, None, components)
                .is_err(),
            "forged evidence must be rejected"
        );
    }
}

#[test]
fn wallet_known_price_failure_rejects_before_dispatch() {
    for mode in [AccountingMode::WalletOnly, AccountingMode::WalletAndCost] {
        assert_eq!(
            FrozenDispatchPricingV5::try_new(
                rating(mode),
                Some(credit()),
                None,
                &[missing_price_fact()]
            ),
            Err(DispatchPricingAdmissionError::KnownPriceUnavailable(
                PriceSelectionError::MissingPrice
            ))
        );
    }
}

#[test]
fn unmatched_declared_image_spec_is_frozen_for_non_wallet_and_rejected_for_wallet() {
    use crate::{
        model::BillingScene,
        usage::v2::{IMAGE_OUTPUT_FINAL, ImageSpec, ImageSpecSource, ImageSpecValue},
    };
    for mode in AccountingMode::ALL {
        let mut component = fixture::component(mode);
        component.identity.scene = BillingScene::ImageGeneration;
        component.profile.scene = BillingScene::ImageGeneration;
        let card = crate::cost::preflight::tests::card(BillingScene::ImageGeneration, "USD", true);
        component.profile.rate_card_id = Some(card.rate_card_id);
        let FrozenComponentPricingV1::Ready(price) = &mut component.pricing else {
            panic!()
        };
        price.rate_card = FrozenRateCardAny::V2(card);
        component.wallet_fx = mode
            .requires_wallet()
            .then(|| FrozenFxConversionV2::identity(fixture::currency()));
        let rating = RatingContextV5::try_new(
            fixture::REQUEST_ID,
            fixture::PRICING_AT,
            mode.requires_wallet().then(fixture::currency),
            vec![component],
        )
        .unwrap();
        let dimension = ImageSpecValue {
            value: 512,
            source: ImageSpecSource::RequestDeclared,
        };
        let fact = KnownDispatchPriceFactV3 {
            component_id: 1,
            selector: PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            tier_basis_quantity: None,
            image_spec: Some(ImageSpec {
                width: Some(dimension.clone()),
                height: Some(dimension),
                ..ImageSpec::default()
            }),
        };
        let result = FrozenDispatchPricingV5::try_new(
            rating,
            mode.requires_wallet().then(credit),
            None,
            &[fact],
        );
        if mode.requires_wallet() {
            assert_eq!(
                result,
                Err(DispatchPricingAdmissionError::KnownPriceUnavailable(
                    PriceSelectionError::UnmatchedSpec
                ))
            );
        } else {
            let result = result.unwrap();
            let FrozenComponentPricingV1::Ready(price) = &result.rating.components()[0].pricing
            else {
                panic!("real card must remain frozen")
            };
            assert_eq!(
                price.dispatch_price_issues[0].reason,
                PriceSelectionError::UnmatchedSpec
            );
            assert_eq!(
                price.dispatch_price_issues[0]
                    .fact
                    .image_spec
                    .as_ref()
                    .unwrap()
                    .width
                    .as_ref()
                    .unwrap()
                    .value,
                512
            );
        }
    }
}

#[test]
fn all_sixteen_component_policies_apply_one_wallet_requirement() {
    for primary in AccountingMode::ALL {
        for tool in AccountingMode::ALL {
            let (_, rating) = fixture::mixed_context(primary, tool);
            let needs = primary.requires_wallet() || tool.requires_wallet();
            let snapshot =
                FrozenDispatchPricingV5::try_new(rating, needs.then(credit), None, &[]).unwrap();
            assert_eq!(snapshot.credit.is_some(), needs);
        }
    }
}

#[test]
fn credit_identity_status_and_balance_cannot_be_bypassed() {
    let wallet = rating(AccountingMode::WalletOnly);
    assert_eq!(
        FrozenDispatchPricingV5::try_new(wallet.clone(), None, None, &[]),
        Err(DispatchPricingAdmissionError::InvalidCredit)
    );
    let mut closed = credit();
    closed.status = CreditAccountStatus::Closed;
    assert_eq!(
        FrozenDispatchPricingV5::try_new(wallet.clone(), Some(closed), None, &[]),
        Err(DispatchPricingAdmissionError::CreditClosed)
    );
    let mut exhausted = credit();
    exhausted.available_amount_picos = 0;
    assert_eq!(
        FrozenDispatchPricingV5::try_new(wallet.clone(), Some(exhausted), None, &[]),
        Err(DispatchPricingAdmissionError::CreditExhausted)
    );
    let mut future = credit();
    future.verified_at += 1;
    assert_eq!(
        FrozenDispatchPricingV5::try_new(wallet, Some(future), None, &[]),
        Err(DispatchPricingAdmissionError::InvalidCredit)
    );
    assert_eq!(
        FrozenDispatchPricingV5::try_new(
            rating(AccountingMode::CostOnly),
            Some(credit()),
            None,
            &[]
        ),
        Err(DispatchPricingAdmissionError::InvalidCredit)
    );
}

#[test]
fn duplicate_unknown_facts_and_expired_boundaries_are_invalid_in_every_mode() {
    for mode in AccountingMode::ALL {
        let credit = mode.requires_wallet().then(credit);
        let unknown = KnownDispatchPriceFactV3 {
            component_id: 99,
            ..missing_price_fact()
        };
        assert_eq!(
            FrozenDispatchPricingV5::try_new(rating(mode), credit.clone(), None, &[unknown]),
            Err(DispatchPricingAdmissionError::InvalidKnownFact)
        );
        assert_eq!(
            FrozenDispatchPricingV5::try_new(
                rating(mode),
                credit.clone(),
                None,
                &[missing_price_fact(), missing_price_fact()]
            ),
            Err(DispatchPricingAdmissionError::InvalidKnownFact)
        );
        assert_eq!(
            FrozenDispatchPricingV5::try_new(rating(mode), credit, Some(fixture::PRICING_AT), &[]),
            Err(DispatchPricingAdmissionError::InvalidBoundary)
        );
    }
}
