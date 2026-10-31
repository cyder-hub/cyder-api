use super::*;
use crate::{
    cost::{
        accounting::AccountingMode,
        rate_card::{v2::PriceSelectorV2, v5::*},
        rating::v22::*,
    },
    fx::FxRatio,
    model::BillingScene,
    usage::v2::*,
};

fn id(value: i64) -> FactIdV22 {
    FactIdV22::try_new(value).unwrap()
}
fn frozen(
    tool: bool,
    mode: AccountingMode,
    currency: MoneyCurrencyV22,
    factor: Option<u32>,
) -> FrozenOwnerPricingV22 {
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
    let pricing = ValidatedPricingPayloadV5::try_new(
        scene,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::Usage { key },
                        unit_price: UnitPriceV5::Flat {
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
    FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
        model_version_id: id(if tool { 20 } else { 10 }),
        billing_profile_version_id: id(if tool { 21 } else { 11 }),
        scene,
        mode,
        card: Some(
            FrozenRateCardV5::try_new(
                id(if tool { 8 } else { 7 }),
                currency,
                pricing,
                0,
                None,
                100,
            )
            .unwrap(),
        ),
        adjustment: factor.map(|f| FrozenAdjustmentV22::try_new(id(30), f).unwrap()),
        token_contract: TokenPriceContractV22::NativeDimensions,
        image_namespaces: ImageSpecNamespacesV22::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}
fn context(
    primary: FrozenOwnerPricingV22,
    tools: Vec<FrozenOwnerPricingV22>,
    wallet: MoneyCurrencyV22,
    num: i64,
    den: i64,
) -> FrozenRequestPricingV24 {
    FrozenRequestPricingV24::try_new(
        100,
        primary,
        tools
            .into_iter()
            .enumerate()
            .map(|(i, o)| ((i + 2) as u16, o))
            .collect(),
        Some(wallet),
        FrozenRequestFxV22::try_new(id(50), FxRatio::try_new(num, den).unwrap(), 99).unwrap(),
    )
    .unwrap()
}
fn observed(primary: Option<u64>, tools: &[Option<u64>]) -> NormalizedRequestUsageV24 {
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
                UsageProducerProfileV2::HostedImageTool
            } else {
                UsageProducerProfileV2::OpenAiConversation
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
    normalize_request_usage_v24(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

#[test]
fn frozen_tool_buffer_reserves_all_allocated_slots_and_finds_stable_component_ids() {
    let mut ctx = context(
        frozen(false, AccountingMode::CostOnly, MoneyCurrencyV22::Usd, None),
        vec![frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            None,
        )],
        MoneyCurrencyV22::Usd,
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
            >= small + 1024 * std::mem::size_of::<(u16, FrozenOwnerPricingV22)>()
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
            (MoneyCurrencyV22::Usd, MoneyCurrencyV22::Usd, 3, 3),
            (MoneyCurrencyV22::Usd, MoneyCurrencyV22::Cny, 3, 5),
            (MoneyCurrencyV22::Cny, MoneyCurrencyV22::Usd, 2, 2),
            (MoneyCurrencyV22::Cny, MoneyCurrencyV22::Cny, 2, 3),
        ] {
            let ctx = context(frozen(false, mode, from, None), vec![], to, 3, 2);
            let rated = rate_request_v24(observed(Some(3), &[]), Some(&ctx)).unwrap();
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
                    .contains(AccountingFlagsV24::COST_INCLUDED),
                mode.includes_cost()
            );
            assert_eq!(
                owner
                    .money
                    .accounting_flags
                    .contains(AccountingFlagsV24::WALLET_REQUIRED),
                mode.requires_wallet()
            );
            assert_eq!(rated.cost_debit_picos, mode.requires_wallet().then_some(-w));
            assert_eq!(
                owner.cost_status,
                if mode.includes_cost() {
                    owner.pricing_status
                } else {
                    PricingStatusV22::NotBillable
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
        MoneyCurrencyV22::Usd,
        None,
    );
    let mut missing = primary.draft().clone();
    missing.card = None;
    let tool = frozen(
        true,
        AccountingMode::WalletAndCost,
        MoneyCurrencyV22::Cny,
        Some(500_000),
    );
    let ctx = context(
        FrozenOwnerPricingV22::try_new(missing).unwrap(),
        vec![tool],
        MoneyCurrencyV22::Usd,
        3,
        2,
    );
    let rated = rate_request_v24(observed(None, &[Some(3)]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.amount_picos.get(), 0);
    assert_eq!(rated.primary.pricing_status, PricingStatusV22::Unrated);
    assert_eq!(rated.tools[0].owner.money.amount_picos.get(), 2);
    assert_eq!(rated.tools[0].owner.money.usd_amount_picos.get(), 1);
    assert_eq!(rated.tools[0].owner.money.wallet_amount_picos.get(), 1);
    assert_eq!(rated.cost_debit_picos, Some(-1));
    assert!(
        rated
            .primary_pricing_flags()
            .contains(PricingFlagsV24::ADJUSTMENT)
    );
    assert!(rated.primary_pricing_flags().has_issue());
    assert!(!rated.tools[0].owner.pricing_flags.has_issue());
    assert_eq!(rated.tools[0].call_count, None);
    let no_call = rate_request_v24(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert!(no_call.tools.is_empty());
    assert!(
        !no_call
            .primary_pricing_flags()
            .contains(PricingFlagsV24::ADJUSTMENT)
    );
}

#[test]
fn zero_wallet_does_not_include_positive_usd_and_same_currency_tiny_debit_survives_zero_usd() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletOnly,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![],
        MoneyCurrencyV22::Cny,
        1,
        3,
    );
    let rated = rate_request_v24(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 1);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 0);
    assert!(
        !rated
            .primary
            .money
            .accounting_flags
            .contains(AccountingFlagsV24::WALLET_USD_INCLUDED)
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletOnly,
            MoneyCurrencyV22::Cny,
            None,
        ),
        vec![],
        MoneyCurrencyV22::Cny,
        3,
        1,
    );
    let rated = rate_request_v24(observed(Some(1), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 0);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 1);
    assert_eq!(rated.cost_debit_picos, Some(-1));
    assert!(
        rated
            .primary
            .money
            .accounting_flags
            .contains(AccountingFlagsV24::WALLET_USD_INCLUDED)
    );
}

#[test]
fn same_context_and_participation_merge_already_rounded_money_without_reconversion() {
    let tool = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Usd,
        None,
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrencyV22::Cny,
        3,
        2,
    );
    let rated = rate_request_v24(observed(Some(0), &[Some(1), Some(1)]), Some(&ctx)).unwrap();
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
    assert!(rated.fx[0].uses.contains(&FxOwnerUseV24 {
        tool_ordinal: Some(0),
        usage: FxUseV24::UsdToWallet
    }));
}

#[test]
fn different_participation_never_merges_wallet_usd_from_unpaid_units() {
    let tool = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Usd,
        None,
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrencyV22::Cny,
        1,
        3,
    );
    let rated = rate_request_v24(observed(Some(0), &[Some(1), Some(2)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.tools[0].owner.money.wallet_amount_picos.get(), 0);
    assert_eq!(rated.tools[1].owner.money.wallet_amount_picos.get(), 1);
    let mut totals = crate::statistics::v24::MoneyTotalsV24::default();
    for tool in rated.tools {
        totals.observe(tool.owner.money).unwrap();
    }
    assert_eq!(totals.wallet[&MoneyCurrencyV22::Cny].usd_picos, 2);
}

#[test]
fn fx_overflow_preserves_pricing_and_never_invents_a_debit() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![],
        MoneyCurrencyV22::Cny,
        i64::MAX,
        1,
    );
    let rated = rate_request_v24(observed(Some(2), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.amount_picos.get(), 2);
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 2);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 0);
    assert_eq!(
        rated.primary.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    assert_eq!(rated.cost_debit_picos, None);
    assert_eq!(rated.fx[0].issues[0].usage, FxUseV24::UsdToWallet);
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletOnly,
            MoneyCurrencyV22::Cny,
            None,
        ),
        vec![],
        MoneyCurrencyV22::Cny,
        1,
        i64::MAX,
    );
    let rated = rate_request_v24(observed(Some(2), &[]), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.money.usd_amount_picos.get(), 0);
    assert_eq!(rated.primary.money.wallet_amount_picos.get(), 2);
    assert_eq!(rated.cost_debit_picos, Some(-2));
    assert_eq!(rated.fx[0].issues[0].usage, FxUseV24::PricingToUsd);
}

#[test]
fn missing_usage_known_zero_partial_money_and_unsent_are_separate() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![],
        MoneyCurrencyV22::Usd,
        3,
        2,
    );
    let unknown = rate_request_v24(observed(None, &[]), Some(&ctx)).unwrap();
    assert_eq!(unknown.primary.money.amount_picos.get(), 0);
    assert!(
        unknown
            .primary
            .pricing_flags
            .contains(PricingFlagsV24::UNKNOWN_USAGE)
    );
    assert_eq!(unknown.cost_debit_picos, None);
    let zero = rate_request_v24(observed(Some(0), &[]), Some(&ctx)).unwrap();
    assert_eq!(zero.primary.money.amount_picos.get(), 0);
    assert!(
        !zero
            .primary
            .pricing_flags
            .contains(PricingFlagsV24::UNKNOWN_USAGE)
    );
    assert_eq!(
        zero.primary.wallet_settlement_status,
        WalletSettlementStatusV22::Settled
    );
    let mut partial = observed(Some(5), &[]);
    partial.primary.as_mut().unwrap().summary.flags = partial
        .primary
        .as_ref()
        .unwrap()
        .summary
        .flags
        .with_status(Some(UsageStatusV22::FinalPartial));
    partial
        .primary
        .as_mut()
        .unwrap()
        .body
        .issues
        .push(PricingIssueV22 {
            code: PricingIssueCodeV22::UnknownSpec,
            selector: None,
            at_dispatch: None,
        });
    let partial = rate_request_v24(partial, Some(&ctx)).unwrap();
    assert_eq!(partial.primary.money.wallet_amount_picos.get(), 5);
    assert_eq!(
        partial.primary.wallet_settlement_status,
        WalletSettlementStatusV22::PartiallySettled
    );
    assert_eq!(partial.cost_debit_picos, Some(-5));
    let unsent = rate_request_v24(NormalizedRequestUsageV24::default(), None).unwrap();
    assert_eq!(unsent.request_usage_status, None);
    assert!(unsent.tools.is_empty());
    assert_eq!(unsent.primary.money.pricing_currency, None);
}

#[test]
fn immutable_context_mismatch_cross_provider_and_ledger_overflow_fail() {
    let tool = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Usd,
        None,
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![tool.clone(), tool],
        MoneyCurrencyV22::Usd,
        3,
        2,
    );
    let mut invalid = observed(Some(0), &[Some(1)]);
    invalid.tools[0].identity.provider_id = 2;
    assert_eq!(
        rate_request_v24(invalid, Some(&ctx)).unwrap_err(),
        PricingV24Error::Context("cross-provider tool")
    );
    let mut invalid = observed(Some(0), &[]);
    invalid.primary.as_mut().unwrap().identity.model_version_id = 99;
    assert!(rate_request_v24(invalid, Some(&ctx)).is_err());
    assert!(rate_request_v24(observed(Some(0), &[]), None).is_err());
    assert_eq!(
        rate_request_v24(
            observed(Some(0), &[Some(i64::MAX as u64), Some(1)]),
            Some(&ctx)
        )
        .unwrap_err(),
        PricingV24Error::MoneyOverflow
    );
}

#[test]
fn distinct_frozen_context_and_owner_overflow_keep_independent_rows() {
    let primary = frozen(
        false,
        AccountingMode::ValuationOnly,
        MoneyCurrencyV22::Usd,
        None,
    );
    let first = frozen(true, AccountingMode::CostOnly, MoneyCurrencyV22::Usd, None);
    let second = frozen(
        true,
        AccountingMode::CostOnly,
        MoneyCurrencyV22::Usd,
        Some(1_000_000),
    );
    let ctx = context(
        primary.clone(),
        vec![first.clone(), second],
        MoneyCurrencyV22::Usd,
        3,
        2,
    );
    let rated = rate_request_v24(observed(Some(0), &[Some(1), Some(1)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    let ctx = context(
        primary,
        vec![first.clone(), first],
        MoneyCurrencyV22::Usd,
        3,
        2,
    );
    let rated = rate_request_v24(
        observed(Some(0), &[Some(i64::MAX as u64), Some(1)]),
        Some(&ctx),
    )
    .unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.cost_debit_picos, None);
    let mut totals = crate::statistics::v24::MoneyTotalsV24::default();
    for tool in rated.tools {
        totals.observe(tool.owner.money).unwrap();
    }
    assert_eq!(
        totals.cost[&MoneyCurrencyV22::Usd].usd_picos,
        i128::from(i64::MAX) + 1
    );
}

#[test]
fn nonadjacent_merged_tools_keep_unique_fx_failure_references() {
    let first = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Cny,
        None,
    );
    let different = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Cny,
        Some(1_000_000),
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            None,
        ),
        vec![first.clone(), different, first],
        MoneyCurrencyV22::Usd,
        1,
        i64::MAX,
    );
    let rated =
        rate_request_v24(observed(Some(0), &[Some(2), Some(2), Some(2)]), Some(&ctx)).unwrap();
    assert_eq!(rated.tools.len(), 2);
    assert_eq!(rated.fx[0].issues.len(), 2);
    assert_eq!(rated.fx[0].uses.len(), 2);
    assert_eq!(rated.tools[0].owner.money.amount_picos.get(), 4);
    assert_eq!(rated.cost_debit_picos, None);
}
