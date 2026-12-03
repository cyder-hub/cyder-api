use crate::cost::price_calculation::CostIssueCode;
use crate::cost::rate_card::{PriceSelectionError, PriceSelector};
use crate::cost::rating::{
    DiagnosticCostParticipation, FrozenOwnerPricing, ImageSpecNamespaces, PricingError,
    TokenPriceContract,
};
use crate::request_evidence::facts::{
    BillingImage, BillingImageLabel, BillingPrice, BillingUsage, BillingUsageRole,
    MAX_PRICING_ISSUES, MoneyCurrency, Nonnegative, PricingFlags, PricingIssue, PricingIssueCode,
    PricingStatus, RequestCharge, UsageDimension,
};
use crate::usage::reconcile::{OwnerBillingUsage, quantity_mask};
use crate::{
    cost::{
        price_calculation::{
            PriceCalculationCoverage, PriceCalculationImage, PriceCalculationInput, calculate_price,
        },
        rate_card::{CurrencyCode, PriceProfile},
    },
    usage::observation::*,
};
use std::collections::BTreeMap;

pub(crate) struct OwnerPrice {
    pub body: OwnerBillingUsage,
    pub charge: Option<RequestCharge>,
    pub amount: Option<i64>,
    pub status: PricingStatus,
    pub flags: u8,
}
fn key(q: &BillingUsage) -> UsageQuantityKey {
    UsageQuantityKey {
        measure: q.measure,
        direction: q.direction,
        modality: q.modality,
        cache: q.cache_kind,
        purpose: q.purpose,
        scope: UsageObservationScope::Component,
    }
}
fn same_axis(a: &BillingUsage, b: &BillingUsage) -> bool {
    a.measure == b.measure && a.direction == b.direction && a.purpose == b.purpose
}
fn mapped_key(
    q: &BillingUsage,
    profile: &PriceProfile,
    contract: TokenPriceContract,
) -> UsageQuantityKey {
    let k = key(q);
    if contract == TokenPriceContract::WireTotals
        && k.measure == UsageMeasure::Token
        && k.modality == UsageModality::All
        && !profile
            .base
            .items
            .iter()
            .any(|i| i.selector == PriceSelector::Usage { key: k })
    {
        let text = UsageQuantityKey {
            modality: UsageModality::Text,
            ..k
        };
        if profile
            .base
            .items
            .iter()
            .any(|i| i.selector == PriceSelector::Usage { key: text })
        {
            return text;
        }
    }
    k
}
fn pricing_issue(code: PricingIssueCode) -> PricingIssue {
    PricingIssue {
        code,
        selector: None,
        at_dispatch: None,
    }
}
fn push(issues: &mut Vec<PricingIssue>, issue: PricingIssue) {
    if !issues.contains(&issue) {
        issues.push(issue);
    }
}
fn price(unit: i64, amount: i64) -> BillingPrice {
    BillingPrice {
        unit_amount_picos: Nonnegative::try_new(unit).expect("validated price"),
        amount_picos: Nonnegative::try_new(amount).expect("nonnegative amount"),
    }
}
fn map_issue(code: CostIssueCode) -> Option<PricingIssueCode> {
    Some(match code {
        CostIssueCode::MissingUsage => return None,
        CostIssueCode::MissingPrice => PricingIssueCode::MissingPrice,
        CostIssueCode::UnknownSpec => PricingIssueCode::UnknownSpec,
        CostIssueCode::UnmatchedSpec => PricingIssueCode::UnmatchedSpec,
        CostIssueCode::TierBasisUnknown => PricingIssueCode::TierBasisUnknown,
        CostIssueCode::ImageQuantityConflict => PricingIssueCode::ImageQuantityConflict,
        CostIssueCode::Overflow => PricingIssueCode::Overflow,
        CostIssueCode::ComponentMismatch => PricingIssueCode::ComponentMismatch,
        CostIssueCode::MissingBinding => PricingIssueCode::MissingBinding,
        CostIssueCode::MissingFx => return None,
    })
}
pub(super) fn restore_spec(image: &BillingImage, names: &ImageSpecNamespaces) -> Option<ImageSpec> {
    let spec = image.spec.as_ref()?;
    let label = |value: &Option<BillingImageLabel>, namespace: &Option<String>| {
        value
            .as_ref()
            .zip(namespace.as_ref())
            .and_then(|(v, n)| NamespacedImageSpecValue::new(n, v.value.clone(), v.source).ok())
    };
    Some(ImageSpec {
        width: spec.dimensions.as_ref().map(|d| ImageSpecValue {
            value: d.width,
            source: d.source,
        }),
        height: spec.dimensions.as_ref().map(|d| ImageSpecValue {
            value: d.height,
            source: d.source,
        }),
        resolution_tier: label(&spec.resolution, &names.resolution),
        quality: label(&spec.quality, &names.quality),
    })
}
pub(crate) fn rate_owner(
    mut body: OwnerBillingUsage,
    context: &FrozenOwnerPricing,
    pricing_at: i64,
    primary: bool,
    nonfinal: bool,
) -> Result<OwnerPrice, PricingError> {
    if body.usage.len() > MAX_QUANTITIES_PER_COMPONENT
        || body.images.len() > MAX_IMAGE_RESULTS_PER_COMPONENT
        || body.usage.iter().any(|q| q.price.is_some())
        || body.images.iter().any(|i| i.price.is_some())
    {
        return Err(PricingError::InvalidContext(
            "input must be unpriced, bounded observations",
        ));
    }
    if let Some(participation) = context.diagnostic_participation()
        && participation != DiagnosticCostParticipation::Calculate
    {
        let unavailable = matches!(
            participation,
            DiagnosticCostParticipation::PriceUnavailable(_)
        );
        return Ok(OwnerPrice {
            body,
            charge: None,
            amount: None,
            status: if unavailable {
                PricingStatus::RatingFailed
            } else {
                PricingStatus::NotBillable
            },
            flags: if unavailable {
                PricingFlags::UNPRICED as u8
            } else {
                0
            },
        });
    }
    for issue in &context.0.dispatch_issues {
        push(&mut body.issues, issue.clone());
    }
    let Some(card) = &context.0.card else {
        push(
            &mut body.issues,
            pricing_issue(PricingIssueCode::MissingBinding),
        );
        let flags = body.issues.iter().fold(1, |flags, i| {
            flags
                | match i.code {
                    PricingIssueCode::UnknownSpec
                    | PricingIssueCode::TierBasisUnknown
                    | PricingIssueCode::ImageQuantityConflict => 2,
                    _ => 0,
                }
        });
        return Ok(OwnerPrice {
            body,
            charge: None,
            amount: None,
            status: PricingStatus::Unrated,
            flags,
        });
    };
    let (_, profile) = card
        .pricing
        .selected_profile(card.schedule.as_ref().map(|s| s.matched))
        .map_err(|_| PricingError::InvalidContext("selected price branch"))?;
    let has_price = |q: &BillingUsage| {
        profile.base.items.iter().any(|i| {
            i.selector
                == PriceSelector::Usage {
                    key: mapped_key(q, profile, context.0.token_contract),
                }
        })
    };
    // An aggregate and its partitions are alternative representations of one
    // billable quantity. Follow the non-overlapping price shape, never both.
    let selected = (0..body.usage.len())
        .filter(|&i| {
            let q = &body.usage[i];
            if q.accounting_role != Some(BillingUsageRole::Chargeable) {
                return true;
            }
            !body.usage.iter().enumerate().any(|(j, p)| {
                j != i
                    && p.accounting_role == Some(BillingUsageRole::Chargeable)
                    && same_axis(q, p)
                    && has_price(p)
                    && {
                        let qm = quantity_mask(q);
                        let pm = quantity_mask(p);
                        pm != qm && (pm & qm == qm || !has_price(q) && pm & qm == pm)
                    }
            })
        })
        .collect::<Vec<_>>();
    let mut mapping = BTreeMap::new();
    let mut quantities = Vec::new();
    let mut flags = 0;
    for &i in &selected {
        let q = &mut body.usage[i];
        if q.accounting_role == Some(BillingUsageRole::Chargeable) {
            if nonfinal {
                push(
                    &mut q.issues,
                    pricing_issue(PricingIssueCode::UsageConflict),
                );
            }
            if q.unknown_reason.is_some()
                || q.issues.iter().any(|i| {
                    i.code == PricingIssueCode::UsageConflict
                        || i.code == PricingIssueCode::ImageQuantityConflict
                })
            {
                flags |= 2;
            }
        }
        let k = mapped_key(q, profile, context.0.token_contract);
        if mapping.insert(k, i).is_some() {
            return Err(PricingError::InvalidContext(
                "price dimension alias collision",
            ));
        }
        let value = if let Some(n) = q.quantity {
            UsageQuantityValue::Known {
                quantity: n.get() as u64,
                source: q
                    .source
                    .ok_or(PricingError::InvalidContext("missing quantity source"))?,
            }
        } else {
            UsageQuantityValue::Unknown {
                reason: q
                    .unknown_reason
                    .ok_or(PricingError::InvalidContext("missing quantity state"))?,
            }
        };
        quantities.push(UsageQuantity {
            key: k,
            value,
            accounting_role: match q.accounting_role {
                Some(BillingUsageRole::Chargeable) => UsageAccountingRole::Chargeable,
                Some(BillingUsageRole::Detail) => UsageAccountingRole::Detail,
                None => UsageAccountingRole::ReconciliationTotal,
            },
        });
    }
    let specs = body
        .images
        .iter()
        .map(|i| restore_spec(i, &context.0.image_namespaces))
        .collect::<Vec<_>>();
    let images = body
        .images
        .iter()
        .zip(&specs)
        .map(|(i, s)| PriceCalculationImage {
            final_output: i.result_class == ImageResultClass::Final,
            upstream_produced: true,
            spec: s.as_ref(),
            native_id: Some(&i.result_id),
        })
        .collect::<Vec<_>>();
    let currency = CurrencyCode::parse(match card.currency {
        MoneyCurrency::Usd => "USD",
        MoneyCurrency::Cny => "CNY",
    })
    .expect("closed currency");
    let calculation = calculate_price(PriceCalculationInput {
        currency: &currency,
        pricing: &card.pricing,
        schedule_match: card.schedule.as_ref().map(|s| s.matched),
        scene: context.0.scene,
        primary,
        quantities: &quantities,
        image_results: &images,
        pricing_at,
        adjustment_factor_permille: context
            .0
            .adjustment
            .as_ref()
            .map(|a| i64::from(a.factor_permille)),
    })
    .map_err(|_| PricingError::InvalidContext("owner calculation input"))?;
    let mut charge = None;
    for line in &calculation.lines {
        match line.selector {
            PriceSelector::RequestCount => {
                charge = Some(RequestCharge {
                    unit_amount_picos: Nonnegative::try_new(line.unit_amount_picos)
                        .expect("unit price"),
                    amount_picos: Nonnegative::try_new(line.amount_picos).expect("line amount"),
                    issues: vec![],
                })
            }
            PriceSelector::Usage { key } => {
                if let Some(id) = &line.image_result_native_id {
                    let image = body
                        .images
                        .iter_mut()
                        .find(|i| &i.result_id == id)
                        .ok_or(PricingError::InvalidContext("priced image identity"))?;
                    if image.price.is_some() {
                        return Err(PricingError::InvalidContext("duplicate image price"));
                    }
                    image.price = Some(price(line.unit_amount_picos, line.amount_picos));
                } else {
                    let &i = mapping
                        .get(&key)
                        .ok_or(PricingError::InvalidContext("priced quantity identity"))?;
                    body.usage[i].price = Some(price(line.unit_amount_picos, line.amount_picos));
                }
            }
        }
    }
    for raw in &calculation.issues {
        if raw.code == CostIssueCode::MissingUsage {
            flags |= 2;
            continue;
        }
        let Some(code) = map_issue(raw.code) else {
            return Err(PricingError::InvalidContext("unsupported pricing issue"));
        };
        let mut localized = false;
        if matches!(
            code,
            PricingIssueCode::UnknownSpec | PricingIssueCode::UnmatchedSpec
        ) && raw.selector
            == Some(PriceSelector::Usage {
                key: IMAGE_OUTPUT_FINAL,
            })
        {
            for (i, image) in body
                .images
                .iter_mut()
                .enumerate()
                .filter(|(_, i)| i.result_class == ImageResultClass::Final && i.price.is_none())
            {
                let selected = profile.select_price(
                    PriceSelector::Usage {
                        key: IMAGE_OUTPUT_FINAL,
                    },
                    calculation.tier_basis_quantity,
                    specs[i].as_ref(),
                );
                if matches!(
                    (code, selected),
                    (
                        PricingIssueCode::UnknownSpec,
                        Err(PriceSelectionError::UnknownSpec)
                    ) | (
                        PricingIssueCode::UnmatchedSpec,
                        Err(PriceSelectionError::UnmatchedSpec)
                    )
                ) {
                    push(&mut image.issues, pricing_issue(code));
                    localized = true;
                }
            }
        }
        if !localized {
            match raw.selector {
                Some(PriceSelector::Usage { key }) if mapping.contains_key(&key) => push(
                    &mut body.usage[*mapping.get(&key).unwrap()].issues,
                    pricing_issue(code),
                ),
                Some(PriceSelector::RequestCount) if charge.is_some() => {
                    push(&mut charge.as_mut().unwrap().issues, pricing_issue(code))
                }
                selector => {
                    let mut issue = pricing_issue(code);
                    if let Some(PriceSelector::Usage { key: k }) = selector {
                        issue.selector = Some(UsageDimension {
                            measure: k.measure,
                            direction: k.direction,
                            modality: k.modality,
                            cache_kind: k.cache,
                            purpose: k.purpose,
                        });
                    }
                    push(&mut body.issues, issue);
                }
            }
        }
    }
    for issue in body
        .issues
        .iter()
        .chain(body.usage.iter().flat_map(|q| &q.issues))
        .chain(body.images.iter().flat_map(|i| &i.issues))
        .chain(charge.iter().flat_map(|c| &c.issues))
    {
        match issue.code {
            PricingIssueCode::MissingBinding
            | PricingIssueCode::MissingPrice
            | PricingIssueCode::UnmatchedSpec => flags |= 1,
            PricingIssueCode::TierBasisUnknown
            | PricingIssueCode::UnknownSpec
            | PricingIssueCode::ImageQuantityConflict => flags |= 2,
            _ => {}
        }
    }
    let mut status = match calculation.coverage {
        PriceCalculationCoverage::Complete => PricingStatus::Rated,
        PriceCalculationCoverage::Partial => PricingStatus::PartiallyRated,
        PriceCalculationCoverage::Unknown => PricingStatus::Unrated,
        PriceCalculationCoverage::Failed => PricingStatus::RatingFailed,
    };
    if status == PricingStatus::Rated && (flags != 0 || !context.0.dispatch_issues.is_empty()) {
        status = PricingStatus::PartiallyRated;
    }
    if body.issues.len()
        + body.usage.iter().map(|q| q.issues.len()).sum::<usize>()
        + body.images.iter().map(|i| i.issues.len()).sum::<usize>()
        + charge.as_ref().map_or(0, |c| c.issues.len())
        > MAX_PRICING_ISSUES
    {
        return Err(PricingError::InvalidContext("pricing issue bound"));
    }
    Ok(OwnerPrice {
        body,
        charge,
        amount: calculation.adjusted_amount_picos,
        status,
        flags,
    })
}
