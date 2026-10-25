use super::*;
use crate::{
    cost::{
        accounting::AccountingMode,
        rate_card::{v2::PriceSelectorV2, v5::*},
    },
    fx::FxRatio,
    model::BillingScene,
    usage::{v2::*, v22::*},
};

fn id(n: i64) -> FactIdV22 {
    FactIdV22::try_new(n).unwrap()
}
fn quantity(n: Option<i64>, modality: UsageModality) -> UsageV22 {
    UsageV22 {
        measure: UsageMeasure::Token,
        direction: UsageDirection::Output,
        modality,
        cache_kind: UsageCache::NotApplicable,
        purpose: UsagePurpose::Standard,
        accounting_role: Some(BillingUsageRoleV22::Chargeable),
        quantity: n.map(|n| NonnegativeV22::try_new(n).unwrap()),
        source: n.map(|_| UsageQuantitySource::ProviderReported),
        unknown_reason: if n.is_none() {
            Some(UsageUnknownReason::NotObserved)
        } else {
            None
        },
        price: None,
        issues: vec![],
    }
}
fn frozen(
    tool: bool,
    mode: AccountingMode,
    currency: MoneyCurrencyV22,
    unit: i64,
    factor: Option<u32>,
) -> FrozenOwnerPricingV22 {
    let modality = if tool {
        UsageModality::Image
    } else {
        UsageModality::Text
    };
    let scene = if tool {
        BillingScene::HostedImageTool
    } else {
        BillingScene::Conversation
    };
    let selector = PriceSelectorV2::Usage {
        key: UsageQuantityKey {
            modality,
            ..TOKEN_OUTPUT_STANDARD
        },
    };
    let payload = ValidatedPricingPayloadV5::try_new(
        scene,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector,
                        unit_price: UnitPriceV5::Flat { amount_picos: unit },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let card = FrozenRateCardV5::try_new(
        id(if tool { 8 } else { 7 }),
        currency,
        payload,
        0,
        None,
        100,
    )
    .unwrap();
    FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
        model_version_id: id(if tool { 20 } else { 10 }),
        billing_profile_version_id: id(if tool { 21 } else { 11 }),
        scene,
        mode,
        card: Some(card),
        adjustment: factor
            .map(|f| FrozenAdjustmentV22::try_new(id(if tool { 31 } else { 30 }), f).unwrap()),
        token_contract: TokenPriceContractV22::NativeDimensions,
        image_namespaces: ImageSpecNamespacesV22::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}
fn context(
    primary: FrozenOwnerPricingV22,
    tool: Option<FrozenOwnerPricingV22>,
    wallet: Option<MoneyCurrencyV22>,
    num: i64,
    den: i64,
) -> FrozenRequestPricingV22 {
    FrozenRequestPricingV22::try_new(
        100,
        primary,
        tool,
        wallet,
        FrozenRequestFxV22::try_new(id(50), FxRatio::try_new(num, den).unwrap(), 99).unwrap(),
    )
    .unwrap()
}
fn observed(primary: Option<i64>, tool: Option<Option<i64>>) -> NormalizedRequestUsageV22 {
    let mut request = RequestUsageObservation::default();
    for (is_tool, value) in std::iter::once((false, primary)).chain(tool.map(|v| (true, v))) {
        let scene = if is_tool {
            BillingScene::HostedImageTool
        } else {
            BillingScene::Conversation
        };
        let identity = UsageComponentIdentity::new(
            if is_tool { 2 } else { 1 },
            if is_tool {
                UsageComponentRole::HostedImageTool
            } else {
                UsageComponentRole::Primary
            },
            scene,
            1,
            if is_tool { 2 } else { 1 },
            if is_tool { 20 } else { 10 },
            "public",
            "native",
        )
        .unwrap();
        let mut c = UsageComponentObservation::new(
            identity,
            if is_tool {
                UsageProducerProfileV2::HostedImageTool
            } else {
                UsageProducerProfileV2::OpenAiConversation
            },
        )
        .unwrap();
        let zero = if is_tool {
            IMAGE_OUTPUT_FINAL
        } else {
            TOKEN_INPUT_STANDARD
        };
        c.observe_quantity(
            zero,
            0,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        let output = UsageQuantityKey {
            modality: if is_tool {
                UsageModality::Image
            } else {
                UsageModality::Text
            },
            ..TOKEN_OUTPUT_STANDARD
        };
        if let Some(n) = value {
            c.observe_quantity(
                output,
                n as u64,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        } else {
            c.mark_unknown(
                output,
                UsageAccountingRole::Chargeable,
                UsageUnknownReason::NotObserved,
            )
            .unwrap();
        }
        if is_tool {
            c.observe_execution();
        }
        c.observe_terminal();
        request.add_component(c).unwrap();
    }
    normalize_request_usage_v22(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

#[test]
fn mixed_currency_and_separate_adjustments_use_direct_wallet_conversion_and_exact_usd_shares() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(1_500_000),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Cny,
            1_000_000,
            Some(1_000_000),
        )),
        Some(MoneyCurrencyV22::Cny),
        3,
        2,
    );
    let r = rate_request_v22(observed(Some(2), Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(6));
    assert_eq!(r.money.cost_amount_picos, Some(6));
    assert_eq!(r.money.wallet_amount_picos, 10);
    assert_eq!(r.cost_debit_picos, Some(-10));
    assert_eq!(r.money.wallet_usd_amount_picos, Some(7));
    assert_eq!(
        r.money.wallet_shares,
        UsdSharesV22 {
            primary: Some(3),
            tool: Some(4)
        }
    );
    assert_eq!(
        r.money.pricing_shares,
        UsdSharesV22 {
            primary: Some(3),
            tool: Some(3)
        }
    );
    assert_eq!(
        r.billing
            .tool
            .as_ref()
            .unwrap()
            .wallet_amount_picos
            .unwrap()
            .get(),
        5
    );
    assert_eq!(
        r.billing.tool.as_ref().unwrap().source_currency_code,
        Some(MoneyCurrencyV22::Cny)
    );
    assert!(r.money.has_pricing_adjustment);
    assert_eq!(r.billing.fx.len(), 1);
    assert_eq!(r.billing.fx[0].fx_rate_fact_id, id(50));
    assert_eq!(
        r.billing.fx[0].uses,
        vec![
            FxUseV22::ToolToPricing,
            FxUseV22::PrimaryToWallet,
            FxUseV22::WalletToUsd
        ]
    );
}

#[test]
fn all_sixteen_mode_pairs_keep_valuation_cost_and_actual_wallet_independent() {
    for p in AccountingMode::ALL {
        for t in AccountingMode::ALL {
            let wallet =
                (p.requires_wallet() || t.requires_wallet()).then_some(MoneyCurrencyV22::Usd);
            let ctx = context(
                frozen(false, p, MoneyCurrencyV22::Usd, 1_000_000, None),
                Some(frozen(true, t, MoneyCurrencyV22::Usd, 1_000_000, None)),
                wallet,
                7,
                1,
            );
            let r = rate_request_v22(observed(Some(3), Some(Some(5))), Some(&ctx)).unwrap();
            let cost =
                if p.includes_cost() { 3 } else { 0 } + if t.includes_cost() { 5 } else { 0 };
            let debit =
                if p.requires_wallet() { 3 } else { 0 } + if t.requires_wallet() { 5 } else { 0 };
            assert_eq!(r.money.pricing_amount_picos, Some(8));
            assert_eq!(r.money.cost_amount_picos, Some(cost));
            assert_eq!(r.money.wallet_amount_picos, debit);
            assert_eq!(
                r.money.pricing_shares,
                UsdSharesV22 {
                    primary: Some(3),
                    tool: Some(5)
                }
            );
            assert_eq!(
                r.money.cost_shares,
                UsdSharesV22 {
                    primary: Some(if p.includes_cost() { 3 } else { 0 }),
                    tool: Some(if t.includes_cost() { 5 } else { 0 })
                }
            );
            assert_eq!(
                r.money.wallet_shares,
                UsdSharesV22 {
                    primary: Some(if p.requires_wallet() { 3 } else { 0 }),
                    tool: Some(if t.requires_wallet() { 5 } else { 0 })
                }
            );
            assert_eq!(
                r.cost_debit_picos,
                if debit > 0 { Some(-debit) } else { None }
            );
            assert_eq!(
                r.money.cost_status,
                if p.includes_cost() || t.includes_cost() {
                    PricingStatusV22::Rated
                } else {
                    PricingStatusV22::NotBillable
                }
            );
            assert_eq!(
                r.money.wallet_settlement_status,
                if wallet.is_some() {
                    WalletSettlementStatusV22::Settled
                } else {
                    WalletSettlementStatusV22::NotRequired
                }
            );
            assert!(r.billing.fx.is_empty());
        }
    }
}

#[test]
fn unknown_primary_stays_unknown_when_only_the_tool_has_a_known_amount() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        )),
        Some(MoneyCurrencyV22::Usd),
        7,
        1,
    );
    let r = rate_request_v22(observed(None, Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(5));
    assert_eq!(r.money.pricing_status, PricingStatusV22::PartiallyRated);
    assert_eq!(
        r.money.pricing_shares,
        UsdSharesV22 {
            primary: None,
            tool: Some(5)
        }
    );
    assert_eq!(
        r.money.cost_shares,
        UsdSharesV22 {
            primary: None,
            tool: Some(5)
        }
    );
    assert_eq!(r.money.wallet_amount_picos, 0);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    assert_eq!(
        r.money.wallet_shares,
        UsdSharesV22 {
            primary: None,
            tool: Some(0)
        }
    );
    assert_eq!(r.cost_debit_picos, None);
    assert_eq!(r.money.primary_pricing_issue_flags, 2);
}

#[test]
fn unused_tool_and_unsent_request_cannot_create_charges_or_adjustment_hits() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            1_000_000,
            Some(1_000_000),
        )),
        None,
        7,
        1,
    );
    let r = rate_request_v22(observed(Some(0), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(0));
    assert!(!r.money.has_pricing_adjustment);
    assert!(r.tool.is_none() && r.billing.tool.is_none());
    let r = rate_request_v22(NormalizedRequestUsageV22::default(), Some(&ctx)).unwrap();
    assert_eq!(r.billing, BillingV22::default());
    assert_eq!(r.money.pricing_status, PricingStatusV22::NotBillable);
    assert_eq!(r.cost_debit_picos, None);
}

fn replace_prices(
    mut owner: FrozenOwnerPricingV22,
    items: Vec<PriceItemV5>,
) -> FrozenOwnerPricingV22 {
    let old = owner.0.card.as_ref().unwrap();
    let payload = ValidatedPricingPayloadV5::try_new(
        owner.0.scene,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    owner.0.card = Some(
        FrozenRateCardV5::try_new(old.version_id, old.currency, payload, 0, None, 100).unwrap(),
    );
    owner
}
fn item(key: UsageQuantityKey, unit: i64) -> PriceItemV5 {
    PriceItemV5 {
        selector: PriceSelectorV2::Usage { key },
        unit_price: UnitPriceV5::Flat { amount_picos: unit },
        charge_trigger: None,
    }
}

#[test]
fn wholly_unknown_is_null_while_a_true_zero_and_one_times_rule_stay_known() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(1_000_000),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        )),
        Some(MoneyCurrencyV22::Usd),
        7,
        1,
    );
    let r = rate_request_v22(observed(None, Some(None)), Some(&ctx)).unwrap();
    assert_eq!(
        (r.money.pricing_amount_picos, r.money.cost_amount_picos),
        (None, None)
    );
    assert_eq!(r.money.pricing_status, PricingStatusV22::Unrated);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    assert_eq!(
        r.money.wallet_shares,
        UsdSharesV22 {
            primary: None,
            tool: None
        }
    );
    assert!(r.money.has_pricing_adjustment);
    let r = rate_request_v22(observed(Some(0), Some(Some(0))), Some(&ctx)).unwrap();
    assert_eq!(
        (r.money.pricing_amount_picos, r.money.cost_amount_picos),
        (Some(0), Some(0))
    );
    assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::Settled
    );
    assert!(r.money.has_pricing_adjustment);
    assert_eq!(r.cost_debit_picos, None);
}

#[test]
fn missing_price_is_local_and_partial_known_value_is_not_discarded() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        None,
        None,
        7,
        1,
    );
    let mut usage = observed(Some(3), None);
    usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(NonnegativeV22::try_new(4).unwrap());
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(3));
    assert_eq!(r.money.pricing_status, PricingStatusV22::PartiallyRated);
    assert_eq!(r.money.primary_pricing_issue_flags, 1);
    let input = r
        .billing
        .usage
        .iter()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap();
    assert!(input.price.is_none());
    assert_eq!(
        input.issues,
        vec![PricingIssueV22 {
            code: PricingIssueCodeV22::MissingPrice,
            selector: None,
            at_dispatch: None
        }]
    );
    assert!(
        !r.billing
            .issues
            .iter()
            .any(|i| i.code == PricingIssueCodeV22::MissingPrice)
    );
}

#[test]
fn missing_price_and_unknown_usage_are_two_bits_not_two_request_counts() {
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        vec![item(TOKEN_INPUT_STANDARD, 1_000_000)],
    );
    let ctx = context(p, None, None, 7, 1);
    let mut usage = observed(Some(3), None);
    let input = usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap();
    input.quantity = None;
    input.source = None;
    input.unknown_reason = Some(UsageUnknownReason::NotObserved);
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.money.primary_pricing_issue_flags, 3);
    assert_eq!(r.money.pricing_status, PricingStatusV22::Unrated);
    assert_eq!(r.money.pricing_amount_picos, None);
    let json = serde_json::to_string(&r.billing).unwrap();
    assert!(!json.contains("MISSING_USAGE") && !json.contains("MISSING_FX"));
}

#[test]
fn wallet_fx_overflow_is_a_scoped_business_failure_with_no_fake_debit() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        None,
        Some(MoneyCurrencyV22::Cny),
        i64::MAX,
        1,
    );
    let r = rate_request_v22(observed(Some(2), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
    assert_eq!(r.money.pricing_amount_picos, Some(2));
    assert_eq!(r.money.wallet_amount_picos, 0);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    assert_eq!(r.money.wallet_shares.primary, None);
    assert_eq!(r.cost_debit_picos, None);
    assert_eq!(
        r.billing.fx[0].issues,
        vec![FxIssueV22 {
            usage: FxUseV22::PrimaryToWallet,
            code: FxIssueCodeV22::Overflow
        }]
    );
    assert_eq!(r.money.primary_pricing_issue_flags, 0);
}

#[test]
fn request_usd_and_tool_normalization_overflow_abort_instead_of_writing_zero() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            1_000_000,
            None,
        ),
        None,
        None,
        1,
        i64::MAX,
    );
    assert_eq!(
        rate_request_v22(observed(Some(2), None), Some(&ctx)),
        Err(PricingV22Error::UnrepresentableSummary)
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            1_000_000,
            None,
        )),
        None,
        1,
        i64::MAX,
    );
    assert_eq!(
        rate_request_v22(observed(Some(0), Some(Some(2))), Some(&ctx)),
        Err(PricingV22Error::UnrepresentableSummary)
    );
}

#[test]
fn request_sum_overflow_aborts_but_owner_line_overflow_remains_a_rating_failure() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            i64::MAX,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        )),
        None,
        7,
        1,
    );
    assert_eq!(
        rate_request_v22(observed(Some(1_000_000), Some(Some(1))), Some(&ctx)),
        Err(PricingV22Error::UnrepresentableSummary)
    );
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            i64::MAX,
            None,
        ),
        None,
        Some(MoneyCurrencyV22::Usd),
        7,
        1,
    );
    let r = rate_request_v22(observed(Some(i64::MAX), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_status, PricingStatusV22::RatingFailed);
    assert_eq!(r.money.pricing_amount_picos, None);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    assert_eq!(r.cost_debit_picos, None);
    assert!(
        r.billing
            .issues
            .iter()
            .any(|i| i.code == PricingIssueCodeV22::Overflow)
    );
}

#[test]
fn wide_owner_sum_is_adjusted_once_before_the_final_i64_boundary() {
    let unit = i64::MAX / 2 + 1;
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            unit,
            Some(500_000),
        ),
        vec![
            item(TOKEN_INPUT_STANDARD, unit),
            item(TOKEN_OUTPUT_STANDARD, unit),
        ],
    );
    let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let mut usage = observed(Some(1_000_000), None);
    usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(NonnegativeV22::try_new(1_000_000).unwrap());
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(unit));
    assert_eq!(r.money.wallet_amount_picos, unit);
    assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
    assert_eq!(
        r.billing
            .usage
            .iter()
            .filter_map(|q| q.price.as_ref())
            .map(|p| i128::from(p.amount_picos.get()))
            .sum::<i128>(),
        i128::from(i64::MAX) + 1
    );
}

#[test]
fn missing_primary_currency_does_not_get_replaced_with_the_tool_currency() {
    let mut p = frozen(
        false,
        AccountingMode::ValuationOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    p.0.card = None;
    let ctx = context(
        p,
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Cny,
            1_000_000,
            None,
        )),
        Some(MoneyCurrencyV22::Cny),
        7,
        1,
    );
    let r = rate_request_v22(observed(Some(3), Some(Some(7))), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_currency_code, None);
    assert_eq!(r.money.pricing_amount_picos, None);
    assert_eq!(r.money.cost_amount_picos, None);
    assert_eq!(r.money.cost_status, PricingStatusV22::Unrated);
    assert_eq!(r.money.wallet_amount_picos, 7);
    assert_eq!(r.money.wallet_usd_amount_picos, Some(1));
    assert_eq!(
        r.billing.tool.as_ref().unwrap().source_currency_code,
        Some(MoneyCurrencyV22::Cny)
    );
    assert_eq!(
        r.tool.as_ref().unwrap().tool_pricing_status,
        PricingStatusV22::Rated
    );
}

#[test]
fn frozen_adjustment_and_fact_are_unchanged_when_later_configuration_changes() {
    let original = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            1_000_000,
            Some(2_000_000),
        ),
        None,
        None,
        7,
        1,
    );
    let before = rate_request_v22(observed(Some(7), None), Some(&original)).unwrap();
    let later = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Cny,
            1_000_000,
            None,
        ),
        None,
        None,
        8,
        1,
    );
    assert_ne!(
        rate_request_v22(observed(Some(7), None), Some(&later))
            .unwrap()
            .money
            .pricing_amount_picos,
        before.money.pricing_amount_picos
    );
    assert_eq!(
        rate_request_v22(observed(Some(7), None), Some(&original)).unwrap(),
        before
    );
    assert_eq!(before.money.pricing_amount_picos, Some(14));
    assert_eq!(before.money.pricing_usd_amount_picos, Some(2));
    assert_eq!(before.billing.pricing_adjustment_id, Some(id(30)));
}

#[test]
fn public_usd_allocator_rejects_inconsistent_source_totals_and_preserves_unknown_zero() {
    assert_eq!(
        allocate_usd_shares_v22(Some(3), Some(3), Some(1), Some(1), true),
        Err(PricingV22Error::UnrepresentableSummary)
    );
    assert_eq!(
        allocate_usd_shares_v22(Some(0), Some(0), None, Some(0), true).unwrap(),
        UsdSharesV22 {
            primary: None,
            tool: Some(0)
        }
    );
    assert_eq!(
        allocate_usd_shares_v22(Some(0), Some(0), None, None, false)
            .unwrap()
            .primary,
        None
    );
    for (a, u, p, t, expected_p, expected_t) in [
        (3, 1, 1, 2, 0, 1),
        (2, 1, 1, 1, 0, 1),
        (7, 2, 4, 3, 1, 1),
        (0, 0, 0, 0, 0, 0),
    ] {
        assert_eq!(
            allocate_usd_shares_v22(Some(a), Some(u), Some(p), Some(t), true).unwrap(),
            UsdSharesV22 {
                primary: Some(expected_p),
                tool: Some(expected_t)
            }
        );
    }
}

fn image_usage(
    count: Option<u64>,
    images: &[(u32, u32, ImageSpecSource, ImageResultClass)],
) -> NormalizedRequestUsageV22 {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        1,
        10,
        "public",
        "native",
    )
    .unwrap();
    let mut c =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversationImages)
            .unwrap();
    for k in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        c.observe_quantity(
            k,
            0,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    }
    if let Some(n) = count {
        c.observe_quantity(
            IMAGE_OUTPUT_FINAL,
            n,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    } else {
        c.mark_unknown(
            IMAGE_OUTPUT_FINAL,
            UsageAccountingRole::Chargeable,
            UsageUnknownReason::NotObserved,
        )
        .unwrap();
    }
    for (i, (w, h, source, class)) in images.iter().enumerate() {
        c.observe_image_result(
            ImageResultIdentity::new(if i == 0 { "a" } else { "ab" }, "same").unwrap(),
            *class,
            ImageResultSource::ProviderResponse,
            Some(ImageSpec {
                width: Some(ImageSpecValue {
                    value: *w,
                    source: *source,
                }),
                height: Some(ImageSpecValue {
                    value: *h,
                    source: *source,
                }),
                ..Default::default()
            }),
            true,
            true,
        )
        .unwrap();
    }
    c.observe_terminal();
    let mut r = RequestUsageObservation::default();
    r.add_component(c).unwrap();
    normalize_request_usage_v22(&r.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}
fn image_owner(spec: bool) -> FrozenOwnerPricingV22 {
    use crate::cost::rate_card::v2::{ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2};
    let price = if spec {
        UnitPriceV5::SpecTable {
            dimensions: ImageSpecDimensionsV2 {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            rows: vec![(10, 20, 11), (30, 40, 17)]
                .into_iter()
                .map(|(w, h, p)| ImageSpecPriceRowV2 {
                    spec: ImageSpecKeyV2 {
                        width: Some(w),
                        height: Some(h),
                        resolution_tier: None,
                        quality: None,
                    },
                    amount_picos: p,
                })
                .collect(),
            unmatched_spec_default_price: Some(5),
        }
    } else {
        UnitPriceV5::Flat { amount_picos: 10 }
    };
    replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        vec![PriceItemV5 {
            selector: PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            unit_price: price,
            charge_trigger: None,
        }],
    )
}

#[test]
fn per_image_known_contributions_survive_missing_conflicting_and_zero_reported_counts() {
    let ctx = context(image_owner(true), None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let images = [
        (
            10,
            20,
            ImageSpecSource::ProviderReported,
            ImageResultClass::Final,
        ),
        (
            30,
            40,
            ImageSpecSource::DecodedHeader,
            ImageResultClass::Final,
        ),
    ];
    for count in [None, Some(3), Some(0)] {
        let r = rate_request_v22(image_usage(count, &images), Some(&ctx)).unwrap();
        assert_eq!(r.money.pricing_amount_picos, Some(28));
        assert_eq!(r.money.pricing_status, PricingStatusV22::PartiallyRated);
        assert_eq!(r.money.wallet_amount_picos, 28);
        assert_eq!(
            r.money.wallet_settlement_status,
            WalletSettlementStatusV22::PartiallySettled
        );
        let q = r
            .billing
            .usage
            .iter()
            .find(|q| q.measure == UsageMeasure::Image)
            .unwrap();
        assert_eq!(q.quantity.map(|n| n.get()), count.map(|n| n as i64));
        assert!(q.price.is_none());
        assert_eq!(
            r.billing
                .images
                .iter()
                .map(|i| (
                    i.result_id.as_str(),
                    i.price.as_ref().unwrap().amount_picos.get()
                ))
                .collect::<Vec<_>>(),
            vec![("1:asame", 11), ("2:absame", 17)]
        );
        assert_eq!(r.money.primary_pricing_issue_flags, 2);
    }
}

#[test]
fn uniform_and_per_image_prices_are_mutually_exclusive_and_do_not_count_previews() {
    let images = [
        (
            10,
            20,
            ImageSpecSource::ProviderReported,
            ImageResultClass::Final,
        ),
        (
            30,
            40,
            ImageSpecSource::ProviderReported,
            ImageResultClass::Preview,
        ),
    ];
    for spec in [false, true] {
        let ctx = context(image_owner(spec), None, Some(MoneyCurrencyV22::Usd), 7, 1);
        let r = rate_request_v22(image_usage(Some(1), &images), Some(&ctx)).unwrap();
        assert_eq!(
            r.money.pricing_amount_picos,
            Some(if spec { 11 } else { 10 })
        );
        assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
        let q = r
            .billing
            .usage
            .iter()
            .find(|q| q.measure == UsageMeasure::Image)
            .unwrap();
        assert_eq!(q.price.is_some(), !spec);
        assert_eq!(
            r.billing
                .images
                .iter()
                .filter(|i| i.price.is_some())
                .count(),
            if spec { 1 } else { 0 }
        );
        assert!(
            r.billing
                .images
                .iter()
                .find(|i| i.result_class == ImageResultClass::Preview)
                .unwrap()
                .price
                .is_none()
        );
    }
}

#[test]
fn an_unknown_spec_cannot_use_the_unmatched_default_and_issues_stay_on_the_image() {
    let ctx = context(image_owner(true), None, Some(MoneyCurrencyV22::Usd), 7, 1);
    for (source, expected) in [
        (ImageSpecSource::RequestDeclared, None),
        (ImageSpecSource::ProviderReported, Some(5)),
    ] {
        let r = rate_request_v22(
            image_usage(Some(1), &[(50, 60, source, ImageResultClass::Final)]),
            Some(&ctx),
        )
        .unwrap();
        assert_eq!(r.money.pricing_amount_picos, expected);
        if expected.is_none() {
            assert_eq!(r.money.pricing_status, PricingStatusV22::Unrated);
            assert_eq!(
                r.billing.images[0].issues[0].code,
                PricingIssueCodeV22::UnknownSpec
            );
            assert!(r.billing.issues.is_empty());
            assert!(
                !r.billing
                    .usage
                    .iter()
                    .flat_map(|q| &q.issues)
                    .any(|i| i.code == PricingIssueCodeV22::UnknownSpec)
            );
        } else {
            assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
        }
    }
}

#[test]
fn known_uniform_quantity_does_not_invent_images_and_unknown_quantity_stays_unknown() {
    let ctx = context(image_owner(false), None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(image_usage(Some(3), &[]), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(30));
    assert!(r.billing.images.is_empty());
    let r = rate_request_v22(
        image_usage(
            None,
            &[(
                10,
                20,
                ImageSpecSource::ProviderReported,
                ImageResultClass::Final,
            )],
        ),
        Some(&ctx),
    )
    .unwrap();
    assert_eq!(r.money.pricing_amount_picos, None);
    assert!(r.billing.images[0].price.is_none());
    assert_eq!(r.money.pricing_status, PricingStatusV22::Unrated);
}

#[test]
fn request_charge_is_fixed_one_and_requires_an_actual_dispatched_request() {
    let mut owner = frozen(
        false,
        AccountingMode::WalletAndCost,
        MoneyCurrencyV22::Usd,
        0,
        None,
    );
    owner = replace_prices(
        owner,
        vec![PriceItemV5 {
            selector: PriceSelectorV2::RequestCount,
            unit_price: UnitPriceV5::Flat { amount_picos: 17 },
            charge_trigger: Some(crate::cost::rate_card::ChargeTrigger::UpstreamDispatched),
        }],
    );
    let ctx = context(owner, None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(observed(Some(0), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(17));
    assert_eq!(
        r.billing
            .request_charge
            .as_ref()
            .unwrap()
            .amount_picos
            .get(),
        17
    );
    assert_eq!(r.money.wallet_amount_picos, 17);
    assert!(
        rate_request_v22(NormalizedRequestUsageV22::default(), Some(&ctx))
            .unwrap()
            .billing
            .request_charge
            .is_none()
    );
}

#[test]
fn full_modality_wire_totals_keep_existing_text_meter_prices_and_reconciled_tier_basis() {
    let mut p = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    let read = UsageQuantityKey {
        cache: UsageCache::Read,
        ..TOKEN_INPUT_STANDARD
    };
    let items = vec![
        item(TOKEN_INPUT_STANDARD, 0),
        item(read, 0),
        item(TOKEN_OUTPUT_STANDARD, 1_000_000),
    ];
    let mut tier_items = items.clone();
    tier_items[2].unit_price = UnitPriceV5::Flat {
        amount_picos: 2_000_000,
    };
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::InputTotalTokens,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![PriceBandV5 {
                    min_basis_quantity: 100,
                    items: tier_items,
                }],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    p.0.card = Some(
        FrozenRateCardV5::try_new(id(7), MoneyCurrencyV22::Usd, pricing, 0, None, 100).unwrap(),
    );
    p.0.token_contract = TokenPriceContractV22::WireTotals;
    let ctx = context(p, None, None, 7, 1);
    let mut usage = observed(Some(5), None);
    for q in &mut usage.primary.usage {
        q.modality = UsageModality::All;
    }
    usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(NonnegativeV22::try_new(70).unwrap());
    let mut cache = usage
        .primary
        .usage
        .iter()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .clone();
    cache.cache_kind = UsageCache::Read;
    cache.quantity = Some(NonnegativeV22::try_new(30).unwrap());
    usage.primary.usage.push(cache);
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(10));
    assert_eq!(r.money.pricing_status, PricingStatusV22::Rated);
    assert!(
        r.billing
            .usage
            .iter()
            .all(|q| q.modality == UsageModality::All)
    );
    assert_eq!(
        r.billing
            .usage
            .iter()
            .find(|q| q.direction == UsageDirection::Output)
            .unwrap()
            .price
            .as_ref()
            .unwrap()
            .unit_amount_picos
            .get(),
        2_000_000
    );
}

#[test]
fn stopped_dispatch_issue_keeps_its_original_basis_after_terminal_usage_becomes_known() {
    let mut p = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    p.0.dispatch_issues.push(PricingIssueV22 {
        code: PricingIssueCodeV22::TierBasisUnknown,
        selector: Some(UsageDimensionV22 {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Input,
            modality: UsageModality::All,
            cache_kind: UsageCache::Aggregate,
            purpose: UsagePurpose::Standard,
        }),
        at_dispatch: Some(DispatchPriceBasisV22 {
            input_total_tokens: None,
            image_spec: None,
        }),
    });
    let ctx = context(p, None, None, 7, 1);
    let r = rate_request_v22(observed(Some(3), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(3));
    assert_eq!(r.money.pricing_status, PricingStatusV22::PartiallyRated);
    assert_eq!(r.money.primary_pricing_issue_flags, 2);
    assert_eq!(
        r.billing.issues[0]
            .at_dispatch
            .as_ref()
            .unwrap()
            .input_total_tokens,
        None
    );
}

#[test]
fn per_owner_zero_multiplier_never_zeros_the_other_owner_or_loses_the_hit() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(0),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        )),
        Some(MoneyCurrencyV22::Usd),
        7,
        1,
    );
    let r = rate_request_v22(observed(Some(100), Some(Some(3))), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(3));
    assert_eq!(r.money.wallet_amount_picos, 3);
    assert_eq!(
        r.money.pricing_shares,
        UsdSharesV22 {
            primary: Some(0),
            tool: Some(3)
        }
    );
    assert!(r.money.has_pricing_adjustment);
}

#[test]
fn frozen_mixed_currency_matches_the_standalone_decimal_string_golden() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(1_500_000),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Cny,
            1_000_000,
            Some(1_000_000),
        )),
        Some(MoneyCurrencyV22::Cny),
        3,
        2,
    );
    let r = rate_request_v22(observed(Some(2), Some(Some(5))), Some(&ctx)).unwrap();
    let actual = serde_json::json!({"pricing":r.money.pricing_amount_picos.unwrap().to_string(),"cost":r.money.cost_amount_picos.unwrap().to_string(),"wallet":r.money.wallet_amount_picos.to_string(),"pricing_usd":r.money.pricing_usd_amount_picos.unwrap().to_string(),"cost_usd":r.money.cost_usd_amount_picos.unwrap().to_string(),"wallet_usd":r.money.wallet_usd_amount_picos.unwrap().to_string(),"primary_pricing_usd":r.money.pricing_shares.primary.unwrap().to_string(),"tool_pricing_usd":r.money.pricing_shares.tool.unwrap().to_string(),"primary_cost_usd":r.money.cost_shares.primary.unwrap().to_string(),"tool_cost_usd":r.money.cost_shares.tool.unwrap().to_string(),"primary_wallet_usd":r.money.wallet_shares.primary.unwrap().to_string(),"tool_wallet_usd":r.money.wallet_shares.tool.unwrap().to_string(),"tool_wallet":r.billing.tool.as_ref().unwrap().wallet_amount_picos.unwrap().get().to_string(),"cost_debit":r.cost_debit_picos.unwrap().to_string()});
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/mixed-usd-cny.json")).unwrap();
    assert_eq!(actual, golden["expected"]);
    let json = serde_json::to_value(&r.billing).unwrap();
    assert_eq!(json["fx"][0]["fx_rate_fact_id"], "50");
    assert!(json.get("components").is_none() && json.get("schema_version").is_none());
    let text = serde_json::to_string(&json).unwrap();
    for forbidden in [
        "numerator",
        "denominator",
        "subtotal",
        "component_id",
        "model_version_id",
        "pricing_quantity",
    ] {
        assert!(!text.contains(forbidden), "{forbidden}");
    }
}

#[test]
fn issue_flags_union_once_and_only_include_the_selected_financial_scope() {
    let mut p = frozen(
        false,
        AccountingMode::ValuationOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    p.0.card = None;
    let mut t = frozen(
        true,
        AccountingMode::WalletOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    t.0.card = None;
    let ctx = context(p, Some(t), Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(observed(Some(3), Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(r.money.primary_pricing_issue_flags, 1);
    assert_eq!(r.tool.as_ref().unwrap().tool_pricing_issue_flags, 1);
    assert_eq!(r.pricing_issue_flags(), 1);
    assert_eq!(r.cost_issue_flags(), 0);
    assert_eq!(r.wallet_issue_flags(), 1);
    assert!(r.uncertain_settlement());
}

#[test]
fn direct_image_primary_can_price_both_real_tokens_and_images_without_changing_tps_units() {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::ImageGeneration,
        1,
        1,
        10,
        "public",
        "native",
    )
    .unwrap();
    let mut c =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiImages).unwrap();
    let output = UsageQuantityKey {
        modality: UsageModality::Image,
        ..TOKEN_OUTPUT_STANDARD
    };
    for (k, n) in [(output, 203), (IMAGE_OUTPUT_FINAL, 2)] {
        c.observe_quantity(
            k,
            n,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    }
    c.observe_terminal();
    let mut request = RequestUsageObservation::default();
    request.add_component(c).unwrap();
    let usage =
        normalize_request_usage_v22(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::ImageGeneration,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![item(output, 1_000_000), item(IMAGE_OUTPUT_FINAL, 10)],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let mut p = frozen(
        false,
        AccountingMode::WalletAndCost,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    p.0.scene = BillingScene::ImageGeneration;
    p.0.card = Some(
        FrozenRateCardV5::try_new(id(7), MoneyCurrencyV22::Usd, pricing, 0, None, 100).unwrap(),
    );
    let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.usage_summary.primary_output_tokens.unwrap().get(), 203);
    assert_eq!(r.usage_summary.known_token_lower_bound.unwrap().get(), 203);
    assert_eq!(r.usage_summary.known_output_images.unwrap().get(), 2);
    assert_eq!(r.money.pricing_amount_picos, Some(223));
    assert_eq!(r.cost_debit_picos, Some(-223));
}

#[test]
fn unproduced_placeholders_cannot_become_per_image_price_contributions() {
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        1,
        10,
        "public",
        "native",
    )
    .unwrap();
    let mut c =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::OpenAiConversationImages)
            .unwrap();
    for k in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        c.observe_quantity(
            k,
            0,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
    }
    c.observe_quantity(
        IMAGE_OUTPUT_FINAL,
        1,
        UsageQuantitySource::ProviderReported,
        UsageAccountingRole::Chargeable,
        UsageObservationSemantics::TerminalAbsolute,
    )
    .unwrap();
    c.observe_image_result(
        ImageResultIdentity::new("placeholder", "one").unwrap(),
        ImageResultClass::Final,
        ImageResultSource::GatewayDecoded,
        Some(ImageSpec {
            width: Some(ImageSpecValue {
                value: 10,
                source: ImageSpecSource::ProviderReported,
            }),
            height: Some(ImageSpecValue {
                value: 20,
                source: ImageSpecSource::ProviderReported,
            }),
            ..Default::default()
        }),
        false,
        false,
    )
    .unwrap();
    c.observe_terminal();
    let mut request = RequestUsageObservation::default();
    request.add_component(c).unwrap();
    let usage =
        normalize_request_usage_v22(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    assert!(usage.primary.images.is_empty());
    let ctx = context(image_owner(true), None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, None);
    assert_eq!(r.cost_debit_picos, None);
}

#[test]
fn calendar_selection_is_frozen_and_does_not_recompute_at_terminal() {
    use crate::cost::pricing_schedule::*;
    let payload = ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "minute".into(),
            name: "one minute".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
                start_minute: 0,
                end_minute: 1,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    let calendar = v2::PricingScheduleVersionV2 {
        id: 70,
        schedule_id: 71,
        effective_from: 0,
        created_at: 0,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: payload.canonical().to_owned(),
        payload_digest: payload.digest(),
    };
    let profile = |unit| PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items: vec![item(TOKEN_OUTPUT_STANDARD, unit)],
        },
        tiers: vec![],
    };
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(71),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: profile(1_000_000),
                alternate_profile: profile(2_000_000),
            }),
        },
    )
    .unwrap();
    let mut p = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    p.0.card = Some(
        FrozenRateCardV5::try_new(
            id(7),
            MoneyCurrencyV22::Usd,
            pricing,
            0,
            Some(&calendar),
            100,
        )
        .unwrap(),
    );
    let ctx = context(p, None, None, 7, 1);
    assert!(calendar.preview_at(100).unwrap().matched);
    assert!(!calendar.preview_at(120_000).unwrap().matched);
    let r = rate_request_v22(observed(Some(5), None), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(10));
    assert_eq!(
        r.billing.schedule,
        Some(ScheduleReferenceV22 {
            schedule_version_id: id(70),
            matched: true
        })
    );
}

#[test]
fn future_fx_invalid_context_and_a_prepriced_input_fail_closed() {
    let p = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrencyV22::Usd,
        1_000_000,
        None,
    );
    assert!(
        FrozenRequestPricingV22::try_new(
            100,
            p.clone(),
            None,
            None,
            FrozenRequestFxV22::try_new(id(50), FxRatio::try_new(7, 1).unwrap(), 101).unwrap()
        )
        .is_err()
    );
    assert!(FrozenAdjustmentV22::try_new(id(30), 10_000_001).is_err());
    let ctx = context(p, None, None, 7, 1);
    let mut usage = observed(Some(3), None);
    let q = usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Output)
        .unwrap();
    q.price = Some(PriceV22 {
        unit_amount_picos: NonnegativeV22::try_new(1_000_000).unwrap(),
        amount_picos: NonnegativeV22::try_new(3).unwrap(),
    });
    assert!(rate_request_v22(usage, Some(&ctx)).is_err());
    assert!(rate_request_v22(observed(Some(3), None), None).is_err());
}

#[test]
fn native_label_namespace_comes_from_the_frozen_contract_and_is_never_copied_into_billing() {
    use crate::cost::rate_card::v2::{
        ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2, SpecLabelV2,
    };
    for (namespace, expected, code) in [
        (Some("vendor.resolution"), Some(12), None),
        (
            Some("other"),
            None,
            Some(PricingIssueCodeV22::UnmatchedSpec),
        ),
        (None, None, Some(PricingIssueCodeV22::UnknownSpec)),
    ] {
        let mut p = replace_prices(
            image_owner(true),
            vec![PriceItemV5 {
                selector: PriceSelectorV2::Usage {
                    key: IMAGE_OUTPUT_FINAL,
                },
                unit_price: UnitPriceV5::SpecTable {
                    dimensions: ImageSpecDimensionsV2 {
                        pixel_size: false,
                        resolution_tier: true,
                        quality: false,
                    },
                    rows: vec![ImageSpecPriceRowV2 {
                        spec: ImageSpecKeyV2 {
                            width: None,
                            height: None,
                            resolution_tier: Some(
                                SpecLabelV2::new("vendor.resolution", "1K").unwrap(),
                            ),
                            quality: None,
                        },
                        amount_picos: 12,
                    }],
                    unmatched_spec_default_price: None,
                },
                charge_trigger: None,
            }],
        );
        p.0.image_namespaces.resolution = namespace.map(str::to_owned);
        let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
        let mut usage = image_usage(
            Some(1),
            &[(
                10,
                20,
                ImageSpecSource::ProviderReported,
                ImageResultClass::Final,
            )],
        );
        usage.primary.images[0].spec.as_mut().unwrap().resolution = Some(ImageLabelV22 {
            value: "1K".into(),
            source: ImageSpecSource::ProviderReported,
        });
        let r = rate_request_v22(usage, Some(&ctx)).unwrap();
        assert_eq!(r.money.pricing_amount_picos, expected);
        if let Some(code) = code {
            assert_eq!(r.billing.images[0].issues[0].code, code);
        }
        assert!(
            !serde_json::to_string(&r.billing)
                .unwrap()
                .contains("vendor.resolution")
        );
    }
}

#[test]
fn a_known_request_fee_is_preserved_when_image_spec_pricing_is_unknown() {
    let mut p = image_owner(true);
    let mut items =
        p.0.card
            .as_ref()
            .unwrap()
            .pricing
            .payload()
            .standard
            .as_ref()
            .unwrap()
            .base
            .items
            .clone();
    items.push(PriceItemV5 {
        selector: PriceSelectorV2::RequestCount,
        unit_price: UnitPriceV5::Flat { amount_picos: 17 },
        charge_trigger: Some(crate::cost::rate_card::ChargeTrigger::UpstreamDispatched),
    });
    p = replace_prices(p, items);
    let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let r = rate_request_v22(
        image_usage(
            Some(1),
            &[(
                10,
                20,
                ImageSpecSource::RequestDeclared,
                ImageResultClass::Final,
            )],
        ),
        Some(&ctx),
    )
    .unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(17));
    assert_eq!(r.money.pricing_status, PricingStatusV22::PartiallyRated);
    assert_eq!(r.money.wallet_amount_picos, 17);
    assert_eq!(
        r.money.wallet_settlement_status,
        WalletSettlementStatusV22::PartiallySettled
    );
    assert_eq!(r.billing.request_charge.unwrap().amount_picos.get(), 17);
    assert!(r.billing.images[0].price.is_none());
}

#[test]
fn signed_or_unsigned_input_aggregate_overflow_cannot_wrap_the_tier_basis() {
    let quantities = [UsageModality::Text, UsageModality::Image]
        .into_iter()
        .flat_map(|modality| {
            [UsageCache::Uncached, UsageCache::Read, UsageCache::Write]
                .into_iter()
                .map(move |cache| UsageQuantity {
                    key: UsageQuantityKey {
                        modality,
                        cache,
                        ..TOKEN_INPUT_STANDARD
                    },
                    value: UsageQuantityValue::Known {
                        quantity: i64::MAX as u64,
                        source: UsageQuantitySource::ProviderReported,
                    },
                    accounting_role: UsageAccountingRole::Chargeable,
                })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        crate::cost::price_calculation::v5::resolve_input_total(&quantities),
        crate::cost::price_calculation::v5::InputTotalV5::Overflow
    );
    assert!(allocate_usd_shares_v22(Some(-1), Some(-1), Some(-1), None, false).is_err());
    assert!(allocate_usd_shares_v22(None, Some(1), None, None, false).is_err());
    assert!(allocate_usd_shares_v22(Some(2), Some(2), Some(1), None, false).is_err());
}

#[test]
fn rated_money_and_billing_roundtrip_through_the_single_closed_terminal_contract() {
    use crate::{
        channel::{ApiRequestContractId, ChannelApiId},
        enums::*,
    };
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(1_500_000),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Cny,
            1_000_000,
            Some(1_000_000),
        )),
        Some(MoneyCurrencyV22::Cny),
        3,
        2,
    );
    let r = rate_request_v22(observed(Some(2), Some(Some(5))), Some(&ctx)).unwrap();
    let nonnegative = |v: i64| NonnegativeV22::try_new(v).unwrap();
    let amount = |v: Option<i64>| v.map(nonnegative);
    let record:RequestRecordV22=serde_json::from_value(serde_json::json!({
        "record_id":"1","request_id":"00000000-0000-0000-0000-000000000001","user_id":"2","api_key_id":"3","api_key_credential_id":"4","model_id":"9","model_version_id":"10","provider_id":"8","provider_version_id":"9","provider_credential_id":"7","api_id":ChannelApiId::ChatCompletions,"requested_model_name":"public","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":RequestRecordStatus::Success,"visibility":ResponseVisibility::BodyStarted,"upstream_outcome":UpstreamOutcome::Succeeded,"actual_response_mode":ActualResponseMode::Streaming,"upstream_http_status":200,"received_at":100,"persisted_at":200,"total_duration_ms":100
    })).unwrap();
    let data:RequestRecordDataV22=serde_json::from_value(serde_json::json!({
        "request_record_id":"1","record_format_version":22,"upstream_request_sent_after_ms":0,"first_response_body_after_ms":0,"first_token_after_ms":1,
        "usage_status":r.usage_summary.usage_status,"known_token_lower_bound":r.usage_summary.known_token_lower_bound,"known_input_tokens":r.usage_summary.known_input_tokens,"known_cache_read_input_tokens":r.usage_summary.known_cache_read_input_tokens,"known_output_tokens":r.usage_summary.known_output_tokens,"known_input_images":r.usage_summary.known_input_images,"known_output_images":r.usage_summary.known_output_images,"primary_output_tokens":r.usage_summary.primary_output_tokens,
        "pricing_currency_code":r.money.pricing_currency_code,"wallet_currency_code":r.money.wallet_currency_code,"pricing_amount_picos":amount(r.money.pricing_amount_picos),"cost_amount_picos":amount(r.money.cost_amount_picos),"wallet_amount_picos":nonnegative(r.money.wallet_amount_picos),"pricing_usd_amount_picos":amount(r.money.pricing_usd_amount_picos),"cost_usd_amount_picos":amount(r.money.cost_usd_amount_picos),"wallet_usd_amount_picos":amount(r.money.wallet_usd_amount_picos),"pricing_status":r.money.pricing_status,"cost_status":r.money.cost_status,"wallet_settlement_status":r.money.wallet_settlement_status,"has_pricing_adjustment":r.money.has_pricing_adjustment,"primary_pricing_issue_flags":r.money.primary_pricing_issue_flags,
        "detail_json":{"terminal_stage":TerminalStageV22::DownstreamDelivery,"upstream_request_sent_at":100,"actual_upstream_method":"POST","actual_upstream_url":"https://synthetic.invalid/chat","request_contract":ApiRequestContractId::ChatCompletions,"rules_version":6,"producer_profile":UsageProducerProfileV2::OpenAiConversation},"billing_json":r.billing
    })).unwrap();
    let t = r.tool.as_ref().unwrap();
    let tool:RequestRecordToolV22=serde_json::from_value(serde_json::json!({
        "request_record_id":"1","tool_model_version_id":t.tool_model_version_id,"tool_pricing_usd_amount_picos":amount(t.tool_pricing_usd_amount_picos),"tool_cost_usd_amount_picos":amount(t.tool_cost_usd_amount_picos),"tool_wallet_usd_amount_picos":amount(t.tool_wallet_usd_amount_picos),"primary_pricing_status":t.primary_pricing_status,"tool_pricing_status":t.tool_pricing_status,"primary_cost_status":t.primary_cost_status,"tool_cost_status":t.tool_cost_status,"primary_wallet_settlement_status":t.primary_wallet_settlement_status,"tool_wallet_settlement_status":t.tool_wallet_settlement_status,"tool_pricing_issue_flags":t.tool_pricing_issue_flags
    })).unwrap();
    let terminal = TerminalRecordV22::try_new(TerminalRecordInputV22 {
        record,
        data,
        tool: Some(tool),
        artifacts: vec![],
    })
    .unwrap();
    assert_eq!(
        TerminalRecordV22::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    verify_terminal_pricing_v22(&terminal, observed(Some(2), Some(Some(5))), Some(&ctx)).unwrap();
    assert!(
        verify_terminal_pricing_v22(&terminal, observed(Some(3), Some(Some(5))), Some(&ctx))
            .is_err()
    );
    assert!(
        verify_terminal_pricing_v22(&terminal, observed(Some(2), Some(Some(5))), None).is_err()
    );
    let mut changed = terminal.input().clone();
    changed.record.model_version_id = Some(id(99));
    let changed = TerminalRecordV22::try_new(changed).unwrap();
    assert!(
        verify_terminal_pricing_v22(&changed, observed(Some(2), Some(Some(5))), Some(&ctx))
            .is_err()
    );
    let mut changed = terminal.input().clone();
    changed.data.billing_json.rate_card_version_id = Some(id(700));
    let changed = TerminalRecordV22::try_new(changed).unwrap();
    assert!(
        verify_terminal_pricing_v22(&changed, observed(Some(2), Some(Some(5))), Some(&ctx))
            .is_err()
    );
    // Both saved formats retain the same financial facts; only format23 owns
    // source, the send offset and the independent transformation observations.
    use crate::request_evidence::v23::{TerminalRecordInputV23, TerminalRecordV23};
    let mut v23 = serde_json::to_value(terminal.input()).unwrap();
    v23["record"]["request_source"] = serde_json::json!("STANDARD");
    let sent = v23["data"]
        .as_object_mut()
        .unwrap()
        .remove("upstream_request_sent_after_ms")
        .unwrap();
    v23["record"]["upstream_request_sent_after_ms"] = sent;
    v23["data"]["record_format_version"] = serde_json::json!(23);
    v23["data"]["request_transform_status"] = serde_json::json!("PASSTHROUGH");
    v23["data"]["response_transform_status"] = serde_json::json!("PASSTHROUGH");
    let v23: TerminalRecordInputV23 = serde_json::from_value(v23).unwrap();
    let v23 = TerminalRecordV23::try_new(v23).unwrap();
    assert_eq!(
        v23.historical_references(),
        terminal.historical_references()
    );
    assert_eq!(
        TerminalRecordV23::decode(&v23.encode().unwrap()).unwrap(),
        v23
    );
    let recomputed =
        verify_terminal_pricing_v23(&v23, observed(Some(2), Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(recomputed.billing, r.billing);
    assert_eq!(recomputed.money, r.money);
    assert_eq!(recomputed.tool, r.tool);
    assert!(
        verify_terminal_pricing_v23(&v23, observed(Some(3), Some(Some(5))), Some(&ctx)).is_err()
    );
    assert!(
        verify_terminal_pricing_v23(&v23, observed(Some(2), Some(Some(6))), Some(&ctx)).is_err()
    );
    assert!(verify_terminal_pricing_v23(&v23, observed(Some(2), Some(Some(5))), None).is_err());
    let mut changed = v23.input().clone();
    changed.record.model_version_id = Some(id(99));
    assert!(
        verify_terminal_pricing_v23(
            &TerminalRecordV23::try_new(changed).unwrap(),
            observed(Some(2), Some(Some(5))),
            Some(&ctx)
        )
        .is_err()
    );
    let mut changed = v23.input().clone();
    changed.data.billing_json.rate_card_version_id = Some(id(700));
    assert!(
        verify_terminal_pricing_v23(
            &TerminalRecordV23::try_new(changed).unwrap(),
            observed(Some(2), Some(Some(5))),
            Some(&ctx)
        )
        .is_err()
    );
}

#[test]
fn excluded_tool_cost_is_known_zero_when_the_only_participating_cost_is_unknown() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::ValuationOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        )),
        None,
        7,
        1,
    );
    let r = rate_request_v22(observed(None, Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(r.money.cost_amount_picos, None);
    assert_eq!(r.money.cost_status, PricingStatusV22::Unrated);
    assert_eq!(
        r.money.cost_shares,
        UsdSharesV22 {
            primary: None,
            tool: Some(0)
        }
    );
    assert_eq!(
        r.tool.as_ref().unwrap().tool_cost_status,
        PricingStatusV22::NotBillable
    );
    assert_eq!(r.tool.as_ref().unwrap().tool_cost_usd_amount_picos, Some(0));
    assert_eq!(r.cost_issue_flags(), 2);
}

#[test]
fn adjustment_rounds_the_owner_sum_once_instead_of_rounding_each_line() {
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(500_000),
        ),
        vec![
            item(TOKEN_INPUT_STANDARD, 1_000_000),
            item(TOKEN_OUTPUT_STANDARD, 1_000_000),
        ],
    );
    let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
    let mut usage = observed(Some(1), None);
    usage
        .primary
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(NonnegativeV22::try_new(1).unwrap());
    let r = rate_request_v22(usage, Some(&ctx)).unwrap();
    assert_eq!(
        r.billing
            .usage
            .iter()
            .filter_map(|q| q.price.as_ref())
            .map(|p| p.amount_picos.get())
            .collect::<Vec<_>>(),
        vec![1, 1]
    );
    assert_eq!(r.money.pricing_amount_picos, Some(1));
    assert_eq!(r.cost_debit_picos, Some(-1));
}

#[test]
fn direct_tool_wallet_conversion_avoids_the_extra_pico_from_roundtripping_through_primary_currency()
{
    // Tool 1 CNY -> primary 1 USD after half-up. Converting that rounded USD
    // back would debit 2 CNY. The real tool contribution is exactly 1 CNY.
    let ctx = context(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Usd,
            1_000_000,
            Some(1_500_000),
        ),
        Some(frozen(
            true,
            AccountingMode::WalletAndCost,
            MoneyCurrencyV22::Cny,
            1_000_000,
            None,
        )),
        Some(MoneyCurrencyV22::Cny),
        3,
        2,
    );
    let r = rate_request_v22(observed(Some(2), Some(Some(1))), Some(&ctx)).unwrap();
    assert_eq!(r.money.pricing_amount_picos, Some(4));
    assert_eq!(r.money.wallet_amount_picos, 6);
    assert_eq!(r.cost_debit_picos, Some(-6));
    assert_eq!(
        r.billing
            .tool
            .as_ref()
            .unwrap()
            .wallet_amount_picos
            .unwrap()
            .get(),
        1
    );
    assert_eq!(r.money.wallet_usd_amount_picos, Some(4));
    assert_eq!(
        r.money.wallet_shares,
        UsdSharesV22 {
            primary: Some(3),
            tool: Some(1)
        }
    );
    assert!(!r.billing.fx[0].uses.contains(&FxUseV22::ToolToWallet));
}

#[test]
fn an_explicitly_priced_zero_contribution_is_partial_zero_while_unpriced_zero_is_not_known_value() {
    for include_zero in [false, true] {
        let mut items = vec![item(TOKEN_OUTPUT_STANDARD, 1_000_000)];
        if include_zero {
            items.push(item(TOKEN_INPUT_STANDARD, 1_000_000));
        }
        let p = replace_prices(
            frozen(
                false,
                AccountingMode::WalletAndCost,
                MoneyCurrencyV22::Usd,
                1_000_000,
                None,
            ),
            items,
        );
        let ctx = context(p, None, Some(MoneyCurrencyV22::Usd), 7, 1);
        let r = rate_request_v22(observed(None, None), Some(&ctx)).unwrap();
        assert_eq!(
            r.money.pricing_amount_picos,
            if include_zero { Some(0) } else { None }
        );
        assert_eq!(
            r.money.pricing_status,
            if include_zero {
                PricingStatusV22::PartiallyRated
            } else {
                PricingStatusV22::Unrated
            }
        );
        assert_eq!(r.money.wallet_amount_picos, 0);
        assert_eq!(
            r.money.wallet_settlement_status,
            if include_zero {
                WalletSettlementStatusV22::PartiallySettled
            } else {
                WalletSettlementStatusV22::Unsettled
            }
        );
        assert!(r.uncertain_settlement());
        assert_eq!(r.cost_debit_picos, None);
    }
}

#[test]
fn native_payload_budget_counts_frozen_contexts_and_normalized_usage_without_persisting_them() {
    let small = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrencyV22::Usd,
            1_000_000,
            None,
        ),
        None,
        None,
        7,
        1,
    );
    let expected = rate_request_v22(observed(Some(1), None), Some(&small)).unwrap();
    let mut draft = small.primary().draft().clone();
    draft.dispatch_issues = Vec::with_capacity(16_384);
    let reserved = context(
        FrozenOwnerPricingV22::try_new(draft).unwrap(),
        None,
        None,
        7,
        1,
    );
    assert_eq!(
        rate_request_v22(observed(Some(1), None), Some(&reserved)).unwrap(),
        expected
    );
    assert!(reserved.owned_size_bytes().unwrap() > small.owned_size_bytes().unwrap() + 1024 * 1024);
    let mut usage = NormalizedRequestUsageV22::default();
    let minimal = usage.owned_size_bytes().unwrap();
    usage.primary.usage = Vec::with_capacity(16_384);
    assert!(usage.owned_size_bytes().unwrap() > minimal + 1024 * 1024);
}
