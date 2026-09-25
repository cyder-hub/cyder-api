use super::*;
use crate::{
    cost::{
        accounting::AccountingMode,
        rating::{
            v5::FrozenRateCardAny,
            v6::{
                ComponentRatingContextV5, CostComponentStatusV6, FrozenComponentPricingV1,
                PricingUnavailableReason, RatingContextV5, rate_cost_fact_v6,
                tests::{self as fixture, PRICING_AT, REQUEST_ID},
            },
        },
    },
    fx::FxRatio,
};

fn account() -> CreditSettlementAccountV3 {
    CreditSettlementAccountV3 {
        api_key_id: 7,
        credit_account_id: 8,
        account_currency: AccountCurrency::Usd,
    }
}

#[test]
fn all_policy_pairs_settle_only_wallet_components_and_never_create_cost_only_exposure() {
    for primary in AccountingMode::ALL {
        for tool in AccountingMode::ALL {
            let (usage, ctx) = fixture::mixed_context(primary, tool);
            let cost = rate_cost_fact_v6(&usage, &ctx).unwrap();
            let expected = if primary.requires_wallet() { 5 } else { 0 }
                + if tool.requires_wallet() { 2 } else { 0 };
            let has_wallet = primary.requires_wallet() || tool.requires_wallet();
            let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
                &cost,
                &ctx,
                has_wallet.then(account),
            )
            .unwrap();
            if !has_wallet {
                assert!(settlement.is_none());
                continue;
            }
            let settlement = settlement.unwrap();
            assert_eq!(settlement.settlement.schema_version, 3);
            assert_eq!(settlement.settlement.converted_amount_picos, Some(expected));
            assert_eq!(
                settlement.settlement.status,
                CreditSettlementStatus::Settled
            );
            assert_eq!(
                settlement.settlement.components.len(),
                usize::from(primary.requires_wallet()) + usize::from(tool.requires_wallet())
            );
            assert_eq!(settlement.transaction.unwrap().amount_picos, -expected);
            assert_eq!(
                settlement.projection.available_amount_delta_picos,
                -expected
            );
            assert_eq!(settlement.projection.consumed_amount_delta_picos, expected);
            assert_eq!(settlement.projection.unknown_exposure_delta, 0);
        }
    }
}

fn wallet_context(mut component: ComponentRatingContextV5) -> RatingContextV5 {
    component.wallet_fx = Some(FrozenFxConversionV2::identity(fixture::currency()));
    RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        Some(fixture::currency()),
        vec![component],
    )
    .unwrap()
}

#[test]
fn unknown_non_wallet_cost_is_excluded_from_wallet_exposure() {
    let (usage, ctx) =
        fixture::mixed_context(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    let mut components = ctx.components().to_vec();
    components[1].profile.rate_card_id = None;
    components[1].pricing =
        FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::MissingBinding);
    let ctx = RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        Some(fixture::currency()),
        components,
    )
    .unwrap();
    let cost = rate_cost_fact_v6(&usage, &ctx).unwrap();
    assert_eq!(cost.components()[1].status, CostComponentStatusV6::Unrated);
    let terminal = TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(account()))
        .unwrap()
        .unwrap();
    assert_eq!(terminal.settlement.converted_amount_picos, Some(5));
    assert_eq!(terminal.settlement.status, CreditSettlementStatus::Settled);
    assert_eq!(terminal.projection.unknown_exposure_delta, 0);
    assert_eq!(terminal.settlement.components.len(), 1);
}

#[test]
fn partial_wallet_usage_debits_known_amount_but_zero_and_unknown_remain_distinct() {
    let ctx = wallet_context(fixture::component(AccountingMode::WalletOnly));
    for (input, output, expected, status, exposure) in [
        (
            Some(10),
            None,
            Some(10),
            CreditSettlementStatus::PartiallySettled,
            1,
        ),
        (None, None, None, CreditSettlementStatus::Unsettled, 1),
        (
            Some(0),
            Some(0),
            Some(0),
            CreditSettlementStatus::Settled,
            0,
        ),
    ] {
        let cost = rate_cost_fact_v6(&fixture::usage(input, output), &ctx).unwrap();
        let terminal =
            TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(account()))
                .unwrap()
                .unwrap();
        assert_eq!(terminal.settlement.converted_amount_picos, expected);
        assert_eq!(terminal.settlement.status, status);
        assert_eq!(terminal.projection.unknown_exposure_delta, exposure);
        assert_eq!(
            terminal.transaction.is_some(),
            expected.is_some_and(|v| v > 0)
        );
        assert_eq!(
            terminal.projection.consumed_amount_delta_picos,
            expected.unwrap_or(0)
        );
    }
}

#[test]
fn original_currency_and_frozen_wallet_fx_are_independent_and_exact() {
    let mut component = fixture::component(AccountingMode::WalletOnly);
    let eur = CurrencyCode::parse("EUR").unwrap();
    let FrozenComponentPricingV1::Ready(price) = &mut component.pricing else {
        unreachable!()
    };
    let FrozenRateCardAny::V2(card) = &mut price.rate_card else {
        unreachable!()
    };
    card.currency = eur.clone();
    component.wallet_fx = Some(
        FrozenFxConversionV2::rate(
            99,
            eur,
            fixture::currency(),
            FxRatio::try_new(3, 2).unwrap(),
            PRICING_AT - 1,
        )
        .unwrap(),
    );
    let ctx = RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        Some(fixture::currency()),
        vec![component],
    )
    .unwrap();
    let cost = rate_cost_fact_v6(&fixture::usage(Some(5), Some(0)), &ctx).unwrap();
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(5));
    let terminal = TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(account()))
        .unwrap()
        .unwrap();
    assert_eq!(terminal.settlement.converted_amount_picos, Some(8));
    assert_eq!(
        terminal.settlement.components[0].fx,
        SettlementFxEvidenceV3::Rate {
            fx_rate_fact_id: 99
        }
    );
    assert_eq!(terminal.transaction.unwrap().amount_picos, -8);
    let mut changed = ctx.components().to_vec();
    changed[0].wallet_fx = Some(
        FrozenFxConversionV2::missing(CurrencyCode::parse("EUR").unwrap(), fixture::currency())
            .unwrap(),
    );
    let changed =
        RatingContextV5::try_new(REQUEST_ID, PRICING_AT, Some(fixture::currency()), changed)
            .unwrap();
    assert_eq!(
        TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &changed, Some(account())),
        Err(CreditSettlementV3Error::ContextMismatch)
    );
    let missing_cost = rate_cost_fact_v6(&fixture::usage(Some(5), Some(0)), &changed).unwrap();
    let missing =
        TerminalCreditSettlementDraftV3::from_cost_fact(&missing_cost, &changed, Some(account()))
            .unwrap()
            .unwrap();
    assert_eq!(missing.settlement.status, CreditSettlementStatus::Unsettled);
    assert_eq!(missing.settlement.converted_amount_picos, None);
    assert!(missing.transaction.is_none());
}

#[test]
fn missing_invalid_or_unnecessary_account_context_is_rejected() {
    let ctx = wallet_context(fixture::component(AccountingMode::WalletOnly));
    let cost = rate_cost_fact_v6(&fixture::usage(Some(10), Some(0)), &ctx).unwrap();
    assert_eq!(
        TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, None),
        Err(CreditSettlementV3Error::MissingAccount)
    );
    let mut invalid = account();
    invalid.credit_account_id = 0;
    assert_eq!(
        TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(invalid)),
        Err(CreditSettlementV3Error::InvalidIdentity)
    );
    let ctx = fixture::context(AccountingMode::CostOnly);
    let cost = rate_cost_fact_v6(&fixture::usage(Some(10), Some(0)), &ctx).unwrap();
    assert!(
        TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, None)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(account())),
        Err(CreditSettlementV3Error::ContextMismatch)
    );
}

#[test]
fn fx_overflow_records_unknown_exposure_without_a_zero_or_wrapped_debit() {
    let mut component = fixture::component(AccountingMode::WalletOnly);
    let eur = CurrencyCode::parse("EUR").unwrap();
    let FrozenComponentPricingV1::Ready(price) = &mut component.pricing else {
        unreachable!()
    };
    let FrozenRateCardAny::V2(card) = &mut price.rate_card else {
        unreachable!()
    };
    card.currency = eur.clone();
    component.wallet_fx = Some(
        FrozenFxConversionV2::rate(
            99,
            eur,
            fixture::currency(),
            FxRatio::try_new(2, 1).unwrap(),
            PRICING_AT - 1,
        )
        .unwrap(),
    );
    let ctx = RatingContextV5::try_new(
        REQUEST_ID,
        PRICING_AT,
        Some(fixture::currency()),
        vec![component],
    )
    .unwrap();
    let cost = rate_cost_fact_v6(&fixture::usage(Some(i64::MAX as u64), Some(0)), &ctx).unwrap();
    assert_eq!(cost.components()[0].adjusted_amount_picos, Some(i64::MAX));
    let terminal = TerminalCreditSettlementDraftV3::from_cost_fact(&cost, &ctx, Some(account()))
        .unwrap()
        .unwrap();
    assert_eq!(
        terminal.settlement.status,
        CreditSettlementStatus::Unsettled
    );
    assert_eq!(terminal.settlement.converted_amount_picos, None);
    assert_eq!(
        terminal.settlement.components[0].issue,
        Some(CreditSettlementIssueCodeV3::FxOverflow)
    );
    assert_eq!(terminal.projection.unknown_exposure_delta, 1);
    assert_eq!(terminal.projection.available_amount_delta_picos, 0);
    assert!(terminal.transaction.is_none());
}
