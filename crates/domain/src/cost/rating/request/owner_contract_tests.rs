use super::*;
use crate::cost::rate_card::{
    ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow, PriceSelector, SpecLabel,
};
use crate::cost::rating::{
    FrozenAdjustment, FrozenOwnerPricing, FrozenRateCard, FrozenRequestFx, ImageSpecNamespaces,
    OwnerPricingDraft, TokenPriceContract,
};
use crate::request_evidence::facts::{
    BillingImageLabel, BillingPrice, BillingUsage, DispatchPriceBasis, FactId, MoneyCurrency,
    Nonnegative, PricingIssue, PricingIssueCode, PricingStatus, ScheduleReference, UsageDimension,
    WalletSettlementStatus,
};
use crate::usage::observation::UsageProducerProfile;
use crate::usage::owners::{NormalizedRequestUsage, normalize_request_usage};
use crate::{
    cost::{accounting::AccountingMode, rate_card::*},
    fx::FxRatio,
    model::BillingScene,
    usage::observation::*,
};

fn id(n: i64) -> FactId {
    FactId::try_new(n).unwrap()
}

fn frozen(
    tool: bool,
    mode: AccountingMode,
    currency: MoneyCurrency,
    unit: i64,
    factor: Option<u32>,
) -> FrozenOwnerPricing {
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
    let selector = PriceSelector::Usage {
        key: UsageQuantityKey {
            modality,
            ..TOKEN_OUTPUT_STANDARD
        },
    };
    let payload = ValidatedPricingPayload::try_new(
        scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![PriceItem {
                        selector,
                        unit_price: UnitPrice::Flat { amount_picos: unit },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let card = FrozenRateCard::try_new(
        id(if tool { 8 } else { 7 }),
        currency,
        payload,
        0,
        None,
        100,
    )
    .unwrap();
    FrozenOwnerPricing::try_new(OwnerPricingDraft {
        model_version_id: id(if tool { 20 } else { 10 }),
        billing_profile_version_id: id(if tool { 21 } else { 11 }),
        scene,
        mode,
        card: Some(card),
        adjustment: factor
            .map(|f| FrozenAdjustment::try_new(id(if tool { 31 } else { 30 }), f).unwrap()),
        token_contract: TokenPriceContract::NativeDimensions,
        image_namespaces: ImageSpecNamespaces::default(),
        dispatch_issues: vec![],
    })
    .unwrap()
}

fn observed(primary: Option<i64>, tool: Option<Option<i64>>) -> NormalizedRequestUsage {
    observed_with_finality(primary, tool, UsageFactFinality::Final)
}

fn observed_with_finality(
    primary: Option<i64>,
    tool: Option<Option<i64>>,
    finality: UsageFactFinality,
) -> NormalizedRequestUsage {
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
                UsageProducerProfile::HostedImageTool
            } else {
                UsageProducerProfile::OpenAiConversation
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
    normalize_request_usage(&request.freeze(finality).unwrap()).unwrap()
}

fn replace_prices(mut owner: FrozenOwnerPricing, items: Vec<PriceItem>) -> FrozenOwnerPricing {
    let old = owner.0.card.as_ref().unwrap();
    let payload = ValidatedPricingPayload::try_new(
        owner.0.scene,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    owner.0.card =
        Some(FrozenRateCard::try_new(old.version_id, old.currency, payload, 0, None, 100).unwrap());
    owner
}

fn item(key: UsageQuantityKey, unit: i64) -> PriceItem {
    PriceItem {
        selector: PriceSelector::Usage { key },
        unit_price: UnitPrice::Flat { amount_picos: unit },
        charge_trigger: None,
    }
}

fn image_usage(
    count: Option<u64>,
    images: &[(u32, u32, ImageSpecSource, ImageResultClass)],
) -> NormalizedRequestUsage {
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
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversationImages)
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
    normalize_request_usage(&r.freeze(UsageFactFinality::Final).unwrap()).unwrap()
}

fn image_owner(spec: bool) -> FrozenOwnerPricing {
    let price = if spec {
        UnitPrice::SpecTable {
            dimensions: ImageSpecDimensions {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            rows: vec![(10, 20, 11), (30, 40, 17)]
                .into_iter()
                .map(|(w, h, p)| ImageSpecPriceRow {
                    spec: ImageSpecKey {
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
        UnitPrice::Flat { amount_picos: 10 }
    };
    replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            1_000_000,
            None,
        ),
        vec![PriceItem {
            selector: PriceSelector::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            unit_price: price,
            charge_trigger: None,
        }],
    )
}

fn context(
    primary: FrozenOwnerPricing,
    tools: Option<FrozenOwnerPricing>,
    wallet: Option<MoneyCurrency>,
    num: i64,
    den: i64,
) -> FrozenRequestPricing {
    FrozenRequestPricing::try_new(
        100,
        primary,
        tools.into_iter().map(|owner| (2, owner)).collect(),
        wallet,
        FrozenRequestFx::try_new(id(50), FxRatio::try_new(num, den).unwrap(), 99).unwrap(),
    )
    .unwrap()
}
fn pricing_amount(owner: &RatedOwner) -> Option<i64> {
    matches!(
        owner.pricing_status,
        PricingStatus::Rated | PricingStatus::PartiallyRated
    )
    .then_some(owner.money.amount_picos.get())
}

#[test]
fn diagnostic_owner_freezes_cost_participation_without_changing_profile_mode() {
    use crate::cost::rating::{
        DiagnosticCostParticipation as Participation, PricingUnavailableReason as Reason,
    };

    for mode in [
        AccountingMode::ValuationOnly,
        AccountingMode::WalletOnly,
        AccountingMode::CostOnly,
        AccountingMode::WalletAndCost,
    ] {
        for unavailable in [
            None,
            Some(Reason::MissingBinding),
            Some(Reason::MissingEffectiveRateCardVersion),
            Some(Reason::MissingEffectiveScheduleVersion),
            Some(Reason::LookupTimeout),
        ] {
            let mut draft = frozen(false, mode, MoneyCurrency::Usd, 1_000_000, None)
                .draft()
                .clone();
            if unavailable.is_some() {
                draft.card = None;
            }
            let owner = FrozenOwnerPricing::try_for_diagnostic(draft, unavailable).unwrap();
            assert_eq!(owner.draft().mode, mode);
            let (participation, status, amount) = if mode.includes_cost() {
                match unavailable {
                    None => (Participation::Calculate, PricingStatus::Rated, Some(5)),
                    Some(Reason::MissingBinding) => (
                        Participation::MissingBinding,
                        PricingStatus::NotBillable,
                        None,
                    ),
                    Some(Reason::MissingEffectiveRateCardVersion) => (
                        Participation::NoEffectiveRateCard,
                        PricingStatus::NotBillable,
                        None,
                    ),
                    Some(reason) => (
                        Participation::PriceUnavailable(reason),
                        PricingStatus::RatingFailed,
                        None,
                    ),
                }
            } else {
                (
                    Participation::CostDisabled,
                    PricingStatus::NotBillable,
                    None,
                )
            };
            assert_eq!(owner.diagnostic_participation(), Some(participation));
            let ctx = context(owner, None, None, 7, 1);
            let rated = rate_request(observed(Some(5), None), Some(&ctx)).unwrap();
            assert_eq!(rated.primary.pricing_status, status);
            assert_eq!(rated.primary.cost_status, status);
            assert_eq!(pricing_amount(&rated.primary), amount);
            assert_eq!(
                rated.primary.money.pricing_currency,
                amount.map(|_| MoneyCurrency::Usd)
            );
            assert_eq!(
                rated.primary.money.usd_amount_picos.get(),
                amount.unwrap_or(0)
            );
            assert_eq!(
                rated.primary.billing.billing_profile_version_id,
                Some(id(11))
            );
            assert_eq!(
                rated.primary.billing.rate_card_version_id,
                amount.map(|_| id(7))
            );
            assert_eq!(
                rated
                    .primary
                    .usage
                    .known(crate::usage::owners::OwnerQuantity::Output),
                Some(5)
            );
            assert_eq!(
                rated.primary.money.accounting_flags,
                AccountingFlags::try_new(u32::from(status != PricingStatus::NotBillable)).unwrap()
            );
            assert_eq!(rated.wallet_status(), WalletSettlementStatus::NotRequired);
            assert_eq!(rated.primary.money.wallet_currency, None);
            assert_eq!(rated.primary.money.wallet_amount_picos.get(), 0);
            assert_eq!(rated.cost_debit_picos, None);
        }
    }
}

#[test]
fn diagnostic_main_and_tool_keep_priced_zero_partial_and_failure_independent() {
    use crate::cost::rating::PricingUnavailableReason;

    let freeze = |owner: FrozenOwnerPricing, unavailable: Option<PricingUnavailableReason>| {
        let mut draft = owner.draft().clone();
        if unavailable.is_some() {
            draft.card = None;
        }
        FrozenOwnerPricing::try_for_diagnostic(draft, unavailable).unwrap()
    };
    let primary = frozen(
        false,
        AccountingMode::WalletAndCost,
        MoneyCurrency::Usd,
        1_000_000,
        Some(0),
    );
    let tool = frozen(
        true,
        AccountingMode::CostOnly,
        MoneyCurrency::Cny,
        1_000_000,
        None,
    );
    let ctx = context(
        freeze(primary.clone(), None),
        Some(freeze(tool.clone(), None)),
        None,
        7,
        1,
    );
    let rated = rate_request(observed(Some(3), Some(Some(7))), Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&rated.primary), Some(0));
    assert_eq!(
        rated.primary.money.pricing_currency,
        Some(MoneyCurrency::Usd)
    );
    assert_eq!(pricing_amount(&rated.tools[0].owner), Some(7));
    assert_eq!(rated.tools[0].owner.money.usd_amount_picos.get(), 1);
    assert_eq!(rated.cost_debit_picos, None);

    let interrupted = rate_request(
        observed_with_finality(Some(3), Some(Some(7)), UsageFactFinality::NonFinal),
        Some(&ctx),
    )
    .unwrap();
    assert_eq!(
        interrupted.request_usage_status,
        Some(UsageStatus::NonFinal)
    );
    assert_eq!(
        interrupted.primary.cost_status,
        PricingStatus::PartiallyRated
    );
    assert_eq!(pricing_amount(&interrupted.primary), Some(0));
    assert_eq!(pricing_amount(&interrupted.tools[0].owner), Some(7));

    let partial = replace_prices(
        primary,
        vec![
            item(TOKEN_INPUT_STANDARD, 1_000_000),
            item(TOKEN_OUTPUT_STANDARD, 1_000_000),
        ],
    );
    let ctx = context(
        freeze(partial, None),
        Some(freeze(
            tool.clone(),
            Some(PricingUnavailableReason::LookupTimeout),
        )),
        None,
        7,
        1,
    );
    let rated = rate_request(observed(None, Some(Some(7))), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.cost_status, PricingStatus::PartiallyRated);
    assert_eq!(pricing_amount(&rated.primary), Some(0));
    assert_eq!(
        rated.tools[0].owner.cost_status,
        PricingStatus::RatingFailed
    );
    assert_eq!(rated.tools[0].owner.money.pricing_currency, None);

    let disabled = frozen(
        false,
        AccountingMode::WalletOnly,
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    let ctx = context(
        freeze(disabled, None),
        Some(freeze(tool, Some(PricingUnavailableReason::LookupTimeout))),
        None,
        7,
        1,
    );
    let rated = rate_request(observed(Some(1), Some(Some(7))), Some(&ctx)).unwrap();
    assert_eq!(rated.primary.cost_status, PricingStatus::NotBillable);
    assert_eq!(
        rated.tools[0].owner.cost_status,
        PricingStatus::RatingFailed
    );
    assert_eq!(
        rate_request(Default::default(), None)
            .unwrap()
            .primary
            .cost_status,
        PricingStatus::NotBillable
    );
}
#[test]
fn missing_price_is_local_and_partial_known_value_is_not_discarded() {
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrency::Usd,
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
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(Nonnegative::try_new(4).unwrap());
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(3));
    assert_eq!(r.primary.pricing_status, PricingStatus::PartiallyRated);
    assert_eq!((r.primary.pricing_flags.bits() & 3), 1);
    let input = r
        .primary
        .billing
        .usage
        .iter()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap();
    assert!(input.price.is_none());
    assert_eq!(
        input.issues,
        vec![PricingIssue {
            code: PricingIssueCode::MissingPrice,
            selector: None,
            at_dispatch: None
        }]
    );
    assert!(
        !r.primary
            .billing
            .issues
            .iter()
            .any(|i| i.code == PricingIssueCode::MissingPrice)
    );
}

#[test]
fn missing_price_and_unknown_usage_are_two_bits_not_two_request_counts() {
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrency::Usd,
            1_000_000,
            None,
        ),
        vec![item(TOKEN_INPUT_STANDARD, 1_000_000)],
    );
    let ctx = context(p, None, None, 7, 1);
    let mut usage = observed(Some(3), None);
    let input = usage
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap();
    input.quantity = None;
    input.source = None;
    input.unknown_reason = Some(UsageUnknownReason::NotObserved);
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!((r.primary.pricing_flags.bits() & 3), 3);
    assert_eq!(r.primary.pricing_status, PricingStatus::Unrated);
    assert_eq!(pricing_amount(&r.primary), None);
    let json = serde_json::to_string(&r.primary.billing).unwrap();
    assert!(!json.contains("MISSING_USAGE") && !json.contains("MISSING_FX"));
}

#[test]
fn wide_owner_sum_is_adjusted_once_before_the_final_i64_boundary() {
    let unit = i64::MAX / 2 + 1;
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            unit,
            Some(500),
        ),
        vec![
            item(TOKEN_INPUT_STANDARD, unit),
            item(TOKEN_OUTPUT_STANDARD, unit),
        ],
    );
    let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
    let mut usage = observed(Some(1_000_000), None);
    usage
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(Nonnegative::try_new(1_000_000).unwrap());
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(unit));
    assert_eq!(r.primary.money.wallet_amount_picos.get(), unit);
    assert_eq!(r.primary.pricing_status, PricingStatus::Rated);
    assert_eq!(
        r.primary
            .billing
            .usage
            .iter()
            .filter_map(|q| q.price.as_ref())
            .map(|p| i128::from(p.amount_picos.get()))
            .sum::<i128>(),
        i128::from(i64::MAX) + 1
    );
}

#[test]
fn frozen_adjustment_and_fact_are_unchanged_when_later_configuration_changes() {
    let original = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrency::Cny,
            1_000_000,
            Some(2_000),
        ),
        None,
        None,
        7,
        1,
    );
    let before = rate_request(observed(Some(7), None), Some(&original)).unwrap();
    let later = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrency::Cny,
            1_000_000,
            None,
        ),
        None,
        None,
        8,
        1,
    );
    assert_ne!(
        rate_request(observed(Some(7), None), Some(&later))
            .map(|r| pricing_amount(&r.primary))
            .unwrap(),
        pricing_amount(&before.primary)
    );
    assert_eq!(
        rate_request(observed(Some(7), None), Some(&original)).unwrap(),
        before
    );
    assert_eq!(pricing_amount(&before.primary), Some(14));
    assert_eq!(Some(before.primary.money.usd_amount_picos.get()), Some(2));
    assert_eq!(before.primary.billing.pricing_adjustment_id, Some(id(30)));
}

#[test]
fn per_image_known_contributions_survive_missing_conflicting_and_zero_reported_counts() {
    let ctx = context(image_owner(true), None, Some(MoneyCurrency::Usd), 7, 1);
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
        let r = rate_request(image_usage(count, &images), Some(&ctx)).unwrap();
        assert_eq!(pricing_amount(&r.primary), Some(28));
        assert_eq!(r.primary.pricing_status, PricingStatus::PartiallyRated);
        assert_eq!(r.primary.money.wallet_amount_picos.get(), 28);
        assert_eq!(
            r.primary.wallet_settlement_status,
            WalletSettlementStatus::PartiallySettled
        );
        let q = r
            .primary
            .billing
            .usage
            .iter()
            .find(|q| q.measure == UsageMeasure::Image)
            .unwrap();
        assert_eq!(q.quantity.map(|n| n.get()), count.map(|n| n as i64));
        assert!(q.price.is_none());
        assert_eq!(
            r.primary
                .billing
                .images
                .iter()
                .map(|i| (
                    i.result_id.as_str(),
                    i.price.as_ref().unwrap().amount_picos.get()
                ))
                .collect::<Vec<_>>(),
            vec![("1:asame", 11), ("2:absame", 17)]
        );
        assert_eq!((r.primary.pricing_flags.bits() & 3), 2);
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
        let ctx = context(image_owner(spec), None, Some(MoneyCurrency::Usd), 7, 1);
        let r = rate_request(image_usage(Some(1), &images), Some(&ctx)).unwrap();
        assert_eq!(pricing_amount(&r.primary), Some(if spec { 11 } else { 10 }));
        assert_eq!(r.primary.pricing_status, PricingStatus::Rated);
        let q = r
            .primary
            .billing
            .usage
            .iter()
            .find(|q| q.measure == UsageMeasure::Image)
            .unwrap();
        assert_eq!(q.price.is_some(), !spec);
        assert_eq!(
            r.primary
                .billing
                .images
                .iter()
                .filter(|i| i.price.is_some())
                .count(),
            if spec { 1 } else { 0 }
        );
        assert!(
            r.primary
                .billing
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
    let ctx = context(image_owner(true), None, Some(MoneyCurrency::Usd), 7, 1);
    for (source, expected) in [
        (ImageSpecSource::RequestDeclared, None),
        (ImageSpecSource::ProviderReported, Some(5)),
    ] {
        let r = rate_request(
            image_usage(Some(1), &[(50, 60, source, ImageResultClass::Final)]),
            Some(&ctx),
        )
        .unwrap();
        assert_eq!(pricing_amount(&r.primary), expected);
        if expected.is_none() {
            assert_eq!(r.primary.pricing_status, PricingStatus::Unrated);
            assert_eq!(
                r.primary.billing.images[0].issues[0].code,
                PricingIssueCode::UnknownSpec
            );
            assert!(r.primary.billing.issues.is_empty());
            assert!(
                !r.primary
                    .billing
                    .usage
                    .iter()
                    .flat_map(|q| &q.issues)
                    .any(|i| i.code == PricingIssueCode::UnknownSpec)
            );
        } else {
            assert_eq!(r.primary.pricing_status, PricingStatus::Rated);
        }
    }
}

#[test]
fn known_uniform_quantity_does_not_invent_images_and_unknown_quantity_stays_unknown() {
    let ctx = context(image_owner(false), None, Some(MoneyCurrency::Usd), 7, 1);
    let r = rate_request(image_usage(Some(3), &[]), Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(30));
    assert!(r.primary.billing.images.is_empty());
    let r = rate_request(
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
    assert_eq!(pricing_amount(&r.primary), None);
    assert!(r.primary.billing.images[0].price.is_none());
    assert_eq!(r.primary.pricing_status, PricingStatus::Unrated);
}

#[test]
fn request_charge_is_fixed_one_and_requires_an_actual_dispatched_request() {
    let mut owner = frozen(
        false,
        AccountingMode::WalletAndCost,
        MoneyCurrency::Usd,
        0,
        None,
    );
    owner = replace_prices(
        owner,
        vec![PriceItem {
            selector: PriceSelector::RequestCount,
            unit_price: UnitPrice::Flat { amount_picos: 17 },
            charge_trigger: Some(crate::cost::rate_card::ChargeTrigger::UpstreamDispatched),
        }],
    );
    let ctx = context(owner, None, Some(MoneyCurrency::Usd), 7, 1);
    let r = rate_request(observed(Some(0), None), Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(17));
    assert_eq!(
        r.primary
            .billing
            .request_charge
            .as_ref()
            .unwrap()
            .amount_picos
            .get(),
        17
    );
    assert_eq!(r.primary.money.wallet_amount_picos.get(), 17);
    assert!(
        rate_request(NormalizedRequestUsage::default(), Some(&ctx))
            .unwrap()
            .primary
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
        MoneyCurrency::Usd,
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
    tier_items[2].unit_price = UnitPrice::Flat {
        amount_picos: 2_000_000,
    };
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::InputTotalTokens,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items,
                },
                tiers: vec![PriceBand {
                    min_basis_quantity: 100,
                    items: tier_items,
                }],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    p.0.card =
        Some(FrozenRateCard::try_new(id(7), MoneyCurrency::Usd, pricing, 0, None, 100).unwrap());
    p.0.token_contract = TokenPriceContract::WireTotals;
    let ctx = context(p, None, None, 7, 1);
    let mut usage = observed(Some(5), None);
    for q in &mut usage.primary.as_mut().unwrap().body.usage {
        q.modality = UsageModality::All;
    }
    usage
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(Nonnegative::try_new(70).unwrap());
    let mut cache = usage
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .clone();
    cache.cache_kind = UsageCache::Read;
    cache.quantity = Some(Nonnegative::try_new(30).unwrap());
    usage.primary.as_mut().unwrap().body.usage.push(cache);
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(10));
    assert_eq!(r.primary.pricing_status, PricingStatus::Rated);
    assert!(
        r.primary
            .billing
            .usage
            .iter()
            .all(|q| q.modality == UsageModality::All)
    );
    assert_eq!(
        r.primary
            .billing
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
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    p.0.dispatch_issues.push(PricingIssue {
        code: PricingIssueCode::TierBasisUnknown,
        selector: Some(UsageDimension {
            measure: UsageMeasure::Token,
            direction: UsageDirection::Input,
            modality: UsageModality::All,
            cache_kind: UsageCache::Aggregate,
            purpose: UsagePurpose::Standard,
        }),
        at_dispatch: Some(DispatchPriceBasis {
            input_total_tokens: None,
            image_spec: None,
        }),
    });
    let ctx = context(p, None, None, 7, 1);
    let r = rate_request(observed(Some(3), None), Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(3));
    assert_eq!(r.primary.pricing_status, PricingStatus::PartiallyRated);
    assert_eq!((r.primary.pricing_flags.bits() & 3), 2);
    assert_eq!(
        r.primary.billing.issues[0]
            .at_dispatch
            .as_ref()
            .unwrap()
            .input_total_tokens,
        None
    );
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
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiImages).unwrap();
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
        normalize_request_usage(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::ImageGeneration,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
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
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    p.0.scene = BillingScene::ImageGeneration;
    p.0.card =
        Some(FrozenRateCard::try_new(id(7), MoneyCurrency::Usd, pricing, 0, None, 100).unwrap());
    let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(
        r.primary
            .usage
            .known(crate::usage::owners::OwnerQuantity::Output)
            .unwrap(),
        203
    );
    assert_eq!(
        r.primary
            .usage
            .known(crate::usage::owners::OwnerQuantity::LowerBound)
            .unwrap(),
        203
    );
    assert_eq!(
        r.primary
            .usage
            .known(crate::usage::owners::OwnerQuantity::OutputImages)
            .unwrap(),
        2
    );
    assert_eq!(pricing_amount(&r.primary), Some(223));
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
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversationImages)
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
        normalize_request_usage(&request.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    assert!(usage.primary.as_ref().unwrap().body.images.is_empty());
    let ctx = context(image_owner(true), None, Some(MoneyCurrency::Usd), 7, 1);
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), None);
    assert_eq!(r.cost_debit_picos, None);
}

#[test]
fn calendar_selection_is_frozen_and_does_not_recompute_at_terminal() {
    use crate::cost::pricing_schedule::*;
    let payload = ValidatedPricingSchedule::try_new(PricingSchedulePayload {
        timezone: "UTC".into(),
        rules: vec![BaseRule {
            rule_key: "minute".into(),
            name: "one minute".into(),
            day_kind: BaseDayKind::EveryDay,
            intervals: vec![MinuteInterval {
                start_minute: 0,
                end_minute: 1,
            }],
        }],
        include_dates: vec![],
        exclude_dates: vec![],
    })
    .unwrap();
    let calendar = PricingScheduleVersion {
        id: 70,
        schedule_id: 71,
        effective_from: 0,
        created_at: 0,
        cancelled_at: None,
        cancellation_reason: None,
        canonical_payload: payload.canonical().to_owned(),
    };
    let profile = |unit| PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![item(TOKEN_OUTPUT_STANDARD, unit)],
        },
        tiers: vec![],
    };
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(71),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: profile(1_000_000),
                alternate_profile: profile(2_000_000),
            }),
        },
    )
    .unwrap();
    let mut p = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    p.0.card = Some(
        FrozenRateCard::try_new(id(7), MoneyCurrency::Usd, pricing, 0, Some(&calendar), 100)
            .unwrap(),
    );
    let ctx = context(p, None, None, 7, 1);
    assert!(calendar.preview_at(100).unwrap().matched);
    assert!(!calendar.preview_at(120_000).unwrap().matched);
    let r = rate_request(observed(Some(5), None), Some(&ctx)).unwrap();
    assert_eq!(pricing_amount(&r.primary), Some(10));
    assert_eq!(
        r.primary.billing.schedule,
        Some(ScheduleReference {
            schedule_version_id: id(70),
            matched: true
        })
    );
}

#[test]
fn native_label_namespace_comes_from_the_frozen_contract_and_is_never_copied_into_billing() {
    for (namespace, expected, code) in [
        (Some("vendor.resolution"), Some(12), None),
        (Some("other"), None, Some(PricingIssueCode::UnmatchedSpec)),
        (None, None, Some(PricingIssueCode::UnknownSpec)),
    ] {
        let mut p = replace_prices(
            image_owner(true),
            vec![PriceItem {
                selector: PriceSelector::Usage {
                    key: IMAGE_OUTPUT_FINAL,
                },
                unit_price: UnitPrice::SpecTable {
                    dimensions: ImageSpecDimensions {
                        pixel_size: false,
                        resolution_tier: true,
                        quality: false,
                    },
                    rows: vec![ImageSpecPriceRow {
                        spec: ImageSpecKey {
                            width: None,
                            height: None,
                            resolution_tier: Some(
                                SpecLabel::new("vendor.resolution", "1K").unwrap(),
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
        let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
        let mut usage = image_usage(
            Some(1),
            &[(
                10,
                20,
                ImageSpecSource::ProviderReported,
                ImageResultClass::Final,
            )],
        );
        usage.primary.as_mut().unwrap().body.images[0]
            .spec
            .as_mut()
            .unwrap()
            .resolution = Some(BillingImageLabel {
            value: "1K".into(),
            source: ImageSpecSource::ProviderReported,
        });
        let r = rate_request(usage, Some(&ctx)).unwrap();
        assert_eq!(pricing_amount(&r.primary), expected);
        if let Some(code) = code {
            assert_eq!(r.primary.billing.images[0].issues[0].code, code);
        }
        assert!(
            !serde_json::to_string(&r.primary.billing)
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
    items.push(PriceItem {
        selector: PriceSelector::RequestCount,
        unit_price: UnitPrice::Flat { amount_picos: 17 },
        charge_trigger: Some(crate::cost::rate_card::ChargeTrigger::UpstreamDispatched),
    });
    p = replace_prices(p, items);
    let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
    let r = rate_request(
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
    assert_eq!(pricing_amount(&r.primary), Some(17));
    assert_eq!(r.primary.pricing_status, PricingStatus::PartiallyRated);
    assert_eq!(r.primary.money.wallet_amount_picos.get(), 17);
    assert_eq!(
        r.primary.wallet_settlement_status,
        WalletSettlementStatus::PartiallySettled
    );
    assert_eq!(
        r.primary.billing.request_charge.unwrap().amount_picos.get(),
        17
    );
    assert!(r.primary.billing.images[0].price.is_none());
}

#[test]
fn adjustment_rounds_the_owner_sum_once_instead_of_rounding_each_line() {
    let p = replace_prices(
        frozen(
            false,
            AccountingMode::WalletAndCost,
            MoneyCurrency::Usd,
            1_000_000,
            Some(500),
        ),
        vec![
            item(TOKEN_INPUT_STANDARD, 1_000_000),
            item(TOKEN_OUTPUT_STANDARD, 1_000_000),
        ],
    );
    let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
    let mut usage = observed(Some(1), None);
    usage
        .primary
        .as_mut()
        .unwrap()
        .body
        .usage
        .iter_mut()
        .find(|q| q.direction == UsageDirection::Input)
        .unwrap()
        .quantity = Some(Nonnegative::try_new(1).unwrap());
    let r = rate_request(usage, Some(&ctx)).unwrap();
    assert_eq!(
        r.primary
            .billing
            .usage
            .iter()
            .filter_map(|q| q.price.as_ref())
            .map(|p| p.amount_picos.get())
            .collect::<Vec<_>>(),
        vec![1, 1]
    );
    assert_eq!(pricing_amount(&r.primary), Some(1));
    assert_eq!(r.cost_debit_picos, Some(-1));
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
                MoneyCurrency::Usd,
                1_000_000,
                None,
            ),
            items,
        );
        let ctx = context(p, None, Some(MoneyCurrency::Usd), 7, 1);
        let r = rate_request(observed(None, None), Some(&ctx)).unwrap();
        assert_eq!(
            pricing_amount(&r.primary),
            if include_zero { Some(0) } else { None }
        );
        assert_eq!(
            r.primary.pricing_status,
            if include_zero {
                PricingStatus::PartiallyRated
            } else {
                PricingStatus::Unrated
            }
        );
        assert_eq!(r.primary.money.wallet_amount_picos.get(), 0);
        assert_eq!(
            r.primary.wallet_settlement_status,
            if include_zero {
                WalletSettlementStatus::PartiallySettled
            } else {
                WalletSettlementStatus::Unsettled
            }
        );
        assert!(matches!(
            r.primary.wallet_settlement_status,
            WalletSettlementStatus::Unsettled | WalletSettlementStatus::PartiallySettled
        ));
        assert_eq!(r.cost_debit_picos, None);
    }
}

#[test]
fn independent_mixed_currency_owners_convert_directly_without_request_currency_roundtrip() {
    for (tool_quantity, debit) in [(1, 6), (5, 10)] {
        let ctx = context(
            frozen(
                false,
                AccountingMode::WalletAndCost,
                MoneyCurrency::Usd,
                1_000_000,
                Some(1500),
            ),
            Some(frozen(
                true,
                AccountingMode::WalletAndCost,
                MoneyCurrency::Cny,
                1_000_000,
                None,
            )),
            Some(MoneyCurrency::Cny),
            3,
            2,
        );
        let r = rate_request(observed(Some(2), Some(Some(tool_quantity))), Some(&ctx)).unwrap();
        assert_eq!(r.primary.money.amount_picos.get(), 3);
        assert_eq!(r.primary.money.wallet_amount_picos.get(), 5);
        assert_eq!(r.primary.money.usd_amount_picos.get(), 3);
        let tool = &r.tools[0].owner;
        assert_eq!(tool.money.pricing_currency, Some(MoneyCurrency::Cny));
        assert_eq!(tool.money.amount_picos.get(), tool_quantity);
        assert_eq!(tool.money.wallet_amount_picos.get(), tool_quantity);
        assert_eq!(
            tool.money.usd_amount_picos.get(),
            (tool_quantity * 2 + 1) / 3
        );
        assert_eq!(r.cost_debit_picos, Some(-debit));
        assert!(
            r.primary
                .pricing_flags
                .contains(crate::request_evidence::facts::PricingFlags::ADJUSTMENT)
        );
        assert!(
            !tool
                .pricing_flags
                .contains(crate::request_evidence::facts::PricingFlags::ADJUSTMENT)
        );
        assert!(
            r.fx.iter()
                .all(|f| f.uses.iter().all(|u| u.tool_ordinal != Some(0)
                    || u.usage != crate::request_evidence::facts::FxUse::UsdToWallet))
        );
    }
}

#[test]
fn zero_multiplier_and_excluded_tool_keep_the_other_owner_and_unknown_cost_independent() {
    for (primary_factor, tool_factor) in [(0, 1000), (1000, 0)] {
        let ctx = context(
            frozen(
                false,
                AccountingMode::WalletAndCost,
                MoneyCurrency::Usd,
                1_000_000,
                Some(primary_factor),
            ),
            Some(frozen(
                true,
                AccountingMode::WalletAndCost,
                MoneyCurrency::Usd,
                1_000_000,
                Some(tool_factor),
            )),
            Some(MoneyCurrency::Usd),
            7,
            1,
        );
        let r = rate_request(observed(Some(3), Some(Some(5))), Some(&ctx)).unwrap();
        assert_eq!(
            r.primary.money.amount_picos.get(),
            if primary_factor == 0 { 0 } else { 3 }
        );
        assert_eq!(
            r.tools[0].owner.money.amount_picos.get(),
            if tool_factor == 0 { 0 } else { 5 }
        );
        assert_eq!(
            r.cost_debit_picos,
            Some(if primary_factor == 0 { -5 } else { -3 })
        );
        assert!(
            r.primary
                .pricing_flags
                .contains(crate::request_evidence::facts::PricingFlags::ADJUSTMENT)
        );
        assert!(
            r.tools[0]
                .owner
                .pricing_flags
                .contains(crate::request_evidence::facts::PricingFlags::ADJUSTMENT)
        );
    }
    let ctx = context(
        frozen(
            false,
            AccountingMode::CostOnly,
            MoneyCurrency::Usd,
            1_000_000,
            None,
        ),
        Some(frozen(
            true,
            AccountingMode::ValuationOnly,
            MoneyCurrency::Usd,
            1_000_000,
            None,
        )),
        None,
        7,
        1,
    );
    let r = rate_request(observed(None, Some(Some(5))), Some(&ctx)).unwrap();
    assert_eq!(r.primary.cost_status, PricingStatus::Unrated);
    assert_eq!(r.tools[0].owner.cost_status, PricingStatus::NotBillable);
    assert_eq!(r.tools[0].owner.money.amount_picos.get(), 5);
    assert!(
        !r.tools[0]
            .owner
            .money
            .accounting_flags
            .contains(crate::request_evidence::facts::AccountingFlags::COST_INCLUDED)
    );
    assert_eq!(r.cost_debit_picos, None);
}

#[test]
fn future_fx_missing_wallet_and_already_priced_observations_fail_closed() {
    let primary = frozen(
        false,
        AccountingMode::WalletOnly,
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    let fx = FrozenRequestFx::try_new(id(50), FxRatio::try_new(7, 1).unwrap(), 101).unwrap();
    assert!(
        FrozenRequestPricing::try_new(
            100,
            primary.clone(),
            Default::default(),
            Some(MoneyCurrency::Usd),
            fx
        )
        .is_err()
    );
    let fx = FrozenRequestFx::try_new(id(50), FxRatio::try_new(7, 1).unwrap(), 99).unwrap();
    assert!(
        FrozenRequestPricing::try_new(100, primary.clone(), Default::default(), None, fx).is_err()
    );
    let ctx = context(primary, None, Some(MoneyCurrency::Usd), 7, 1);
    let mut usage = observed(Some(1), None);
    usage.primary.as_mut().unwrap().body.usage[0].price = Some(BillingPrice {
        unit_amount_picos: Nonnegative::try_new(1).unwrap(),
        amount_picos: Nonnegative::try_new(0).unwrap(),
    });
    assert!(rate_request(usage, Some(&ctx)).is_err());
}

#[test]
fn pricing_and_usage_reservations_include_allocated_capacity() {
    let mut primary = frozen(
        false,
        AccountingMode::CostOnly,
        MoneyCurrency::Usd,
        1_000_000,
        None,
    );
    primary.0.image_namespaces.quality = Some(String::from("native"));
    let small = context(primary.clone(), None, None, 7, 1)
        .owned_size_bytes()
        .unwrap();
    primary
        .0
        .image_namespaces
        .quality
        .as_mut()
        .unwrap()
        .reserve_exact(8192);
    assert!(
        context(primary, None, None, 7, 1)
            .owned_size_bytes()
            .unwrap()
            >= small + 8192
    );
    let mut usage = observed(Some(1), Some(Some(1)));
    let small = usage.owned_size_bytes().unwrap();
    usage.tools.reserve_exact(32);
    usage.primary.as_mut().unwrap().body.usage.reserve_exact(32);
    assert!(usage.owned_size_bytes().unwrap() >= small + 32 * std::mem::size_of::<BillingUsage>());
}
