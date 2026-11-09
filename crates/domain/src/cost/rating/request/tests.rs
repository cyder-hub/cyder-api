use super::*;
use crate::cost::rate_card::PriceSelector;
use crate::cost::rating::{
    FrozenAdjustment, FrozenOwnerPricing, FrozenRateCard, FrozenRequestFx, ImageSpecNamespaces,
    OwnerPricingDraft, TokenPriceContract,
};
use crate::request_evidence::facts::{AccountingFlags, PricingFlags};
use crate::request_evidence::facts::{
    FactId, FxOwnerUse, FxUse, MoneyCurrency, PricingIssue, PricingIssueCode, PricingStatus,
    UsageStatus, WalletSettlementStatus,
};
use crate::usage::observation::UsageProducerProfile;
use crate::usage::owners::{NormalizedRequestUsage, normalize_request_usage};
use crate::{
    cost::{accounting::AccountingMode, rate_card::*},
    fx::FxRatio,
    model::BillingScene,
    usage::observation::*,
};

fn id(value: i64) -> FactId {
    FactId::try_new(value).unwrap()
}
fn frozen(
    tool: bool,
    mode: AccountingMode,
    currency: MoneyCurrency,
    factor: Option<u32>,
) -> FrozenOwnerPricing {
    let scene = if tool {
        BillingScene::HostedImageTool
    } else {
        BillingScene::Conversation
    };
    let key = if tool {
        UsageQuantityKey {
            modality: UsageModality::Image,
            ..TOKEN_OUTPUT_STANDARD
        }
    } else {
        TOKEN_OUTPUT_STANDARD
    };
    let pricing = ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector: PriceSelector::Usage { key },
                        unit_price: UnitPrice::Flat {
                            amount_picos: 1_000_000,
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    FrozenOwnerPricing::try_new(OwnerPricingDraft {
        model_version_id: id(if tool { 20 } else { 10 }),
        billing_profile_version_id: id(if tool { 21 } else { 11 }),
        scene,
        mode,
        card: Some(
            FrozenRateCard::try_new(
                id(if tool { 8 } else { 7 }),
                currency,
                pricing,
                0,
                None,
                100,
            )
            .unwrap(),
        ),
        adjustment: factor.map(|f| FrozenAdjustment::try_new(id(30), f).unwrap()),
        token_contract: TokenPriceContract::NativeDimensions,
        image_namespaces: ImageSpecNamespaces::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}
fn context(
    primary: FrozenOwnerPricing,
    tools: Vec<FrozenOwnerPricing>,
    wallet: MoneyCurrency,
    num: i64,
    den: i64,
) -> FrozenRequestPricing {
    FrozenRequestPricing::try_new(
        100,
        primary,
        tools
            .into_iter()
            .enumerate()
            .map(|(i, o)| ((i + 2) as u16, o))
            .collect(),
        Some(wallet),
        FrozenRequestFx::try_new(id(50), FxRatio::try_new(num, den).unwrap(), 99).unwrap(),
    )
    .unwrap()
}
fn observed(primary: Option<u64>, tools: &[Option<u64>]) -> NormalizedRequestUsage {
    let mut request = RequestUsageObservation::default();
    for (index, value) in std::iter::once(primary)
        .chain(tools.iter().copied())
        .enumerate()
    {
        let tool = index != 0;
        let identity = UsageComponentIdentity::new(
            (index + 1) as u16,
            if tool {
                UsageComponentRole::HostedImageTool
            } else {
                UsageComponentRole::Primary
            },
            if tool {
                BillingScene::HostedImageTool
            } else {
                BillingScene::Conversation
            },
            1,
            if tool { 2 } else { 1 },
            if tool { 20 } else { 10 },
            "public",
            "native",
        )
        .unwrap();
        let mut component = UsageComponentObservation::new(
            identity,
            if tool {
                UsageProducerProfile::HostedImageTool
            } else {
                UsageProducerProfile::OpenAiConversation
            },
        )
        .unwrap();
        component
            .observe_quantity(
                if tool {
                    IMAGE_OUTPUT_FINAL
                } else {
                    TOKEN_INPUT_STANDARD
                },
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        let key = if tool {
            UsageQuantityKey {
                modality: UsageModality::Image,
                ..TOKEN_OUTPUT_STANDARD
            }
        } else {
            TOKEN_OUTPUT_STANDARD
        };
        if let Some(value) = value {
            component
                .observe_quantity(
                    key,
                    value,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        } else {
            component
                .mark_unknown(
                    key,
                    UsageAccountingRole::Chargeable,
                    UsageUnknownReason::NotObserved,
                )
                .unwrap();
        }
        if tool {
            component.observe_execution();
        }
        component.observe_terminal();
        request.add_component(component).unwrap();
    }
    normalize_request_usage(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

#[test]
fn frozen_tool_buffer_reserves_all_allocated_slots_and_finds_stable_component_ids() {
    let mut ctx = context(
        frozen(false, AccountingMode::CostOnly, MoneyCurrency::Usd, None),
        vec![frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrency::Cny,
            None,
        )],
        MoneyCurrency::Usd,
        7,
        1,
    );
    assert!(ctx.tool(2).is_some());
    assert!(ctx.tool(0).is_none());
    assert!(ctx.tool(3).is_none());
    let small = ctx.owned_size_bytes().unwrap();
    ctx.tools.reserve(1024);
    assert!(
        ctx.owned_size_bytes().unwrap()
            >= small + 1024 * std::mem::size_of::<(u16, FrozenOwnerPricing)>()
    );
}

#[test]
fn every_mode_and_currency_direction_has_independent_p_u_w() {
    for mode in [
        AccountingMode::ValuationOnly,
        AccountingMode::CostOnly,
        AccountingMode::WalletOnly,
        AccountingMode::WalletAndCost,
    ] {
        for (from, to, u, w) in [
            (MoneyCurrency::Usd, MoneyCurrency::Usd, 3, 3),
            (MoneyCurrency::Usd, MoneyCurrency::Cny, 3, 5),
            (MoneyCurrency::Cny, MoneyCurrency::Usd, 2, 2),
            (MoneyCurrency::Cny, MoneyCurrency::Cny, 2, 3),
        ] {
            let ctx = context(frozen(false, mode, from, None), vec![], to, 3, 2);
            let rated = rate_request(observed(Some(3), &[]), Some(&ctx)).unwrap();
            let owner = rated.primary;
            assert_eq!(owner.money.amount_picos.get(), 3);
            assert_eq!(owner.money.usd_amount_picos.get(), u);
            assert_eq!(
                owner.money.wallet_amount_picos.get(),
                if mode.requires_wallet() { w } else { 0 }
            );
            assert_eq!(
                owner
                    .money
                    .accounting_flags
                    .contains(AccountingFlags::COST_INCLUDED),
                mode.includes_cost()
            );
            assert_eq!(
                owner
                    .money
                    .accounting_flags
                    .contains(AccountingFlags::WALLET_REQUIRED),
                mode.requires_wallet()
            );
            assert_eq!(rated.cost_debit_picos, mode.requires_wallet().then_some(-w));
            assert_eq!(
                owner.cost_status,
                if mode.includes_cost() {
                    owner.pricing_status
                } else {
                    PricingStatus::NotBillable
                }
            );
        }
    }
}

#[test]
fn tool_prices_and_wallet_are_independent_of_primary_card_and_mode() {
    let primary = frozen(
        false,
        AccountingMode::ValuationOnly,
        MoneyCurrency::Usd,
        None,
    );
    let mut missing = primary.draft().clone();
    missing.card = None;
    let tool = frozen(
        true,
        AccountingMode::WalletAndCost,
        MoneyCurrency::Cny,
        Some(500),
    );
    let ctx = context(
        FrozenOwnerPricing::try_new(missing).unwrap(),
        vec![tool],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let rated = rate_request(observed(None, &[Some(3)]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.amount_picos.get(), 0);
    assert_eq!(rated.primary.pricing_status, PricingStatus::Unrated);
    assert_eq!(rated.tools[0].owner.money.amount_picos.get(), 2);
    assert_eq!(rated.tools[0].owner.money.usd_amount_picos.get(), 1);
    assert_eq!(rated.tools[0].owner.money.wallet_amount_picos.get(), 1);
    assert_eq!(rated.cost_debit_picos, Some(-1));
    assert!(
        rated
            .primary_pricing_flags()
            .contains(PricingFlags::ADJUSTMENT)
    );
    assert!(rated.primary_pricing_flags().has_issue());
    assert!(!rated.tools[0].owner.pricing_flags.has_issue());
    assert_eq!(rated.tools[0].call_count, None);
    let no_call = rate_request(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert!(no_call.tools.is_empty());
    assert!(
        !no_call
            .primary_pricing_flags()
            .contains(PricingFlags::ADJUSTMENT)
    );
}

#[test]
fn zero_wallet_does_not_include_positive_usd_and_same_currency_tiny_debit_survives_zero_usd() {
    let ctx = context(
        frozen(false, AccountingMode::WalletOnly, MoneyCurrency::Usd, None),
        vec![],
        MoneyCurrency::Cny,
        1,
        3,
    );
    let rated = rate_request(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 1);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 0);
    assert!(
        !rated
            .primary
            .money
            .accounting_flags
            .contains(AccountingFlags::WALLET_USD_INCLUDED)
    );
    let ctx = context(
        frozen(false, AccountingMode::WalletOnly, MoneyCurrency::Cny, None),
        vec![],
        MoneyCurrency::Cny,
        3,
        1,
    );
    let rated = rate_request(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 0);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 1);
    assert_eq!(rated.cost_debit_picos, Some(-1));
    assert!(
        rated
            .primary
            .money
            .accounting_flags
            .contains(AccountingFlags::WALLET_USD_INCLUDED)
    );
}

#[test]
fn same_context_and_participation_merge_already_rounded_money_without_reconversion() {
    let tool = frozen(true, AccountingMode::WalletOnly, MoneyCurrency::Usd, None);
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrency::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrency::Cny,
        3,
        2,
    );
    let rated = rate_request(observed(Some(0), &[Some(1), Some(1)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 1);
    let money = rated.tools[0].owner.money;
    assert_eq!(
        (
            money.amount_picos.get(),
            money.usd_amount_picos.get(),
            money.wallet_amount_picos.get()
        ),
        (2, 2, 4)
    );
    assert_eq!(rated.cost_debit_picos, Some(-4));
    assert_eq!(
        rated.tools[0]
            .owner
            .billing
            .usage
            .iter()
            .find(|q| q.price.is_some())
            .unwrap()
            .price
            .as_ref()
            .unwrap()
            .amount_picos
            .get(),
        2
    );
    assert!(rated.fx[0].uses.iter().all(|u| u.tool_ordinal == Some(0)));
    assert!(rated.fx[0].uses.contains(&FxOwnerUse {
        tool_ordinal: Some(0),
        usage: FxUse::UsdToWallet
    }));
}

#[test]
fn different_participation_never_merges_wallet_usd_from_unpaid_units() {
    let tool = frozen(true, AccountingMode::WalletOnly, MoneyCurrency::Usd, None);
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrency::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrency::Cny,
        1,
        3,
    );
    let rated = rate_request(observed(Some(0), &[Some(1), Some(2)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.tools[0].owner.money.wallet_amount_picos.get(), 0);
    assert_eq!(rated.tools[1].owner.money.wallet_amount_picos.get(), 1);
    let mut totals = crate::statistics::request::MoneyTotals::default();
    for tool in rated.tools {
        totals.observe(tool.owner.money).unwrap();
    }
    assert_eq!(totals.wallet[&MoneyCurrency::Cny].usd_picos, 2);
}

#[test]
fn fx_overflow_preserves_pricing_and_never_invents_a_debit() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            None,
        ),
        vec![],
        MoneyCurrency::Cny,
        i64::MAX,
        1,
    );
    let rated = rate_request(observed(Some(2), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.amount_picos.get(), 2);
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 2);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 0);
    assert_eq!(
        rated.primary.wallet_settlement_status,
        WalletSettlementStatus::Unsettled
    );
    assert_eq!(rated.cost_debit_picos, None);
    assert_eq!(rated.fx[0].issues[0].usage, FxUse::UsdToWallet);
    let ctx = context(
        frozen(false, AccountingMode::WalletOnly, MoneyCurrency::Cny, None),
        vec![],
        MoneyCurrency::Cny,
        1,
        i64::MAX,
    );
    let rated = rate_request(observed(Some(2), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 0);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 2);
    assert_eq!(rated.cost_debit_picos, Some(-2));
    assert_eq!(rated.fx[0].issues[0].usage, FxUse::PricingToUsd);
}

#[test]
fn missing_usage_known_zero_partial_money_and_unsent_are_separate() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            None,
        ),
        vec![],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let unknown = rate_request(observed(None, &[]), Some(&ctx)).unwrap();
    assert_eq!(unknown.primary.money.amount_picos.get(), 0);
    assert!(
        unknown
            .primary
            .pricing_flags
            .contains(PricingFlags::UNKNOWN_USAGE)
    );
    assert_eq!(unknown.cost_debit_picos, None);
    let zero = rate_request(observed(Some(0), &[]), Some(&ctx)).unwrap();
    assert_eq!(zero.primary.money.amount_picos.get(), 0);
    assert!(
        !zero
            .primary
            .pricing_flags
            .contains(PricingFlags::UNKNOWN_USAGE)
    );
    assert_eq!(
        zero.primary.wallet_settlement_status,
        WalletSettlementStatus::Settled
    );
    let mut partial = observed(Some(5), &[]);
    partial.primary.as_mut().unwrap().summary.flags = partial
        .primary
        .as_ref()
        .unwrap()
        .summary
        .flags
        .with_status(Some(UsageStatus::FinalPartial));
    partial
        .primary
        .as_mut()
        .unwrap()
        .body
        .issues
        .push(PricingIssue {
            code: PricingIssueCode::UnknownSpec,
            selector: None,
            at_dispatch: None,
        });
    let partial = rate_request(partial, Some(&ctx)).unwrap();
    assert_eq!(partial.primary.money.wallet_amount_picos.get(), 5);
    assert_eq!(
        partial.primary.wallet_settlement_status,
        WalletSettlementStatus::PartiallySettled
    );
    assert_eq!(partial.cost_debit_picos, Some(-5));
    let unsent = rate_request(NormalizedRequestUsage::default(), None).unwrap();
    assert_eq!(unsent.request_usage_status, None);
    assert!(unsent.tools.is_empty());
    assert_eq!(unsent.primary.money.pricing_currency, None);
}

#[test]
fn immutable_context_mismatch_cross_provider_and_ledger_overflow_fail() {
    let tool = frozen(true, AccountingMode::WalletOnly, MoneyCurrency::Usd, None);
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrency::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let mut invalid = observed(Some(0), &[Some(1)]);
    invalid.tools[0].identity.provider_id = 2;
    assert_eq!(
        rate_request(invalid, Some(&ctx)).unwrap_err(),
        RequestPricingError::Context("cross-provider tool")
    );
    let mut invalid = observed(Some(0), &[]);
    invalid.primary.as_mut().unwrap().identity.model_version_id = 99;
    assert!(rate_request(invalid, Some(&ctx)).is_err());
    assert!(rate_request(observed(Some(0), &[]), None).is_err());
    assert_eq!(
        rate_request(
            observed(Some(0), &[Some(i64::MAX as u64), Some(1)]),
            Some(&ctx)
        )
        .unwrap_err(),
        RequestPricingError::MoneyOverflow
    );
}

#[test]
fn distinct_frozen_context_and_owner_overflow_keep_independent_rows() {
    let primary = frozen(
        false,
        AccountingMode::ValuationOnly,
        MoneyCurrency::Usd,
        None,
    );
    let first = frozen(true, AccountingMode::CostOnly, MoneyCurrency::Usd, None);
    let second = frozen(
        true,
        AccountingMode::CostOnly,
        MoneyCurrency::Usd,
        Some(1_000),
    );
    let ctx = context(
        primary.clone(),
        vec![first.clone(), second],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let rated = rate_request(observed(Some(0), &[Some(1), Some(1)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    let ctx = context(
        primary,
        vec![first.clone(), first],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let rated = rate_request(
        observed(Some(0), &[Some(i64::MAX as u64), Some(1)]),
        Some(&ctx),
    )
    .unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.cost_debit_picos, None);
    let mut totals = crate::statistics::request::MoneyTotals::default();
    for tool in rated.tools {
        totals.observe(tool.owner.money).unwrap();
    }
    assert_eq!(
        totals.cost[&MoneyCurrency::Usd].usd_picos,
        i128::from(i64::MAX) + 1
    );
}

#[test]
fn nonadjacent_merged_tools_keep_unique_fx_failure_references() {
    let first = frozen(true, AccountingMode::WalletOnly, MoneyCurrency::Cny, None);
    let different = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrency::Cny,
        Some(1_000),
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrency::Usd,
            None,
        ),
        vec![first.clone(), different, first],
        MoneyCurrency::Usd,
        1,
        i64::MAX,
    );
    let rated = rate_request(observed(Some(0), &[Some(2), Some(2), Some(2)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.fx[0].issues.len(), 2);
    assert_eq!(rated.fx[0].uses.len(), 2);
    assert_eq!(rated.tools[0].owner.money.amount_picos.get(), 4);
    assert_eq!(rated.cost_debit_picos, None);
}

#[test]
fn permille_bounds_unknown_zero_and_frozen_stop_preserve_owner_results() {
    use crate::cost::pricing_adjustment::PricingAdjustment;
    for (factor, amount) in [
        (0, 0),
        (1, 0),
        (500, 1),
        (1000, 1),
        (1001, 1),
        (1_000_000, 1000),
    ] {
        let ctx = context(
            frozen(
                false,
                AccountingMode::WalletAndCost,
                MoneyCurrency::Usd,
                Some(factor),
            ),
            vec![],
            MoneyCurrency::Cny,
            3,
            2,
        );
        let result = rate_request(observed(Some(1), &[]), Some(&ctx)).unwrap();
        assert_eq!(result.primary.money.amount_picos.get(), amount);
        assert_eq!(result.primary.money.usd_amount_picos.get(), amount);
        // Conversion follows the owner adjustment and has its own half-up boundary.
        assert_eq!(
            result.primary.money.wallet_amount_picos.get(),
            (amount * 3 + 1) / 2
        );
        let unknown = rate_request(observed(None, &[]), Some(&ctx)).unwrap();
        assert_ne!(unknown.primary.pricing_status, PricingStatus::Rated);
        assert_ne!(
            unknown.primary.wallet_settlement_status,
            WalletSettlementStatus::Settled
        );
    }
    assert!(FrozenAdjustment::try_new(id(30), 1_000_001).is_err());
    let adjustment = PricingAdjustment {
        id: 30,
        model_id: 1,
        name: "Half".into(),
        description: None,
        factor_permille: 500,
        starts_at: 100,
        ends_at: 200,
        stopped_at: None,
        created_at: 99,
    };
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            Some(500),
        ),
        vec![],
        MoneyCurrency::Usd,
        3,
        2,
    );
    let before = rate_request(observed(Some(3), &[]), Some(&ctx)).unwrap();
    let stopped = adjustment.plan_stop_at(100).unwrap();
    assert_eq!(stopped.stopped_at, Some(100));
    assert_eq!(before.primary.money.amount_picos.get(), 2);
    assert_eq!(
        rate_request(observed(Some(3), &[]), Some(&ctx)).unwrap(),
        before
    );
}
