use super::*;
use crate::{
    cost::{
        price_calculation::{
            PriceCalculationCoverage, PriceCalculationImage,
            v5::{PriceCalculationInputV5, calculate_price_v5},
        },
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectionError, PriceSelectorV2},
            v5::PriceProfileV5,
        },
        rating::v4::CostIssueCodeV4,
    },
    usage::{
        v2::*,
        v22::{NormalizedUsageV22, quantity_mask_v22},
    },
};
use std::collections::BTreeMap;

pub(crate) struct RatedOwner {
    pub body: NormalizedUsageV22,
    pub charge: Option<RequestChargeV22>,
    pub amount: Option<i64>,
    pub status: PricingStatusV22,
    pub flags: u8,
}
fn key(q: &UsageV22) -> UsageQuantityKey {
    UsageQuantityKey {
        measure: q.measure,
        direction: q.direction,
        modality: q.modality,
        cache: q.cache_kind,
        purpose: q.purpose,
        scope: UsageObservationScope::Component,
    }
}
fn same_axis(a: &UsageV22, b: &UsageV22) -> bool {
    a.measure == b.measure && a.direction == b.direction && a.purpose == b.purpose
}
fn mapped_key(
    q: &UsageV22,
    profile: &PriceProfileV5,
    contract: TokenPriceContractV22,
) -> UsageQuantityKey {
    let k = key(q);
    if contract == TokenPriceContractV22::WireTotals
        && k.measure == UsageMeasure::Token
        && k.modality == UsageModality::All
        && !profile
            .base
            .items
            .iter()
            .any(|i| i.selector == PriceSelectorV2::Usage { key: k })
    {
        let text = UsageQuantityKey {
            modality: UsageModality::Text,
            ..k
        };
        if profile
            .base
            .items
            .iter()
            .any(|i| i.selector == PriceSelectorV2::Usage { key: text })
        {
            return text;
        }
    }
    k
}
fn pricing_issue(code: PricingIssueCodeV22) -> PricingIssueV22 {
    PricingIssueV22 {
        code,
        selector: None,
        at_dispatch: None,
    }
}
fn push(issues: &mut Vec<PricingIssueV22>, issue: PricingIssueV22) {
    if !issues.contains(&issue) {
        issues.push(issue);
    }
}
fn price(unit: i64, amount: i64) -> PriceV22 {
    PriceV22 {
        unit_amount_picos: NonnegativeV22::try_new(unit).expect("validated price"),
        amount_picos: NonnegativeV22::try_new(amount).expect("nonnegative amount"),
    }
}
fn map_issue(code: CostIssueCodeV4) -> Option<PricingIssueCodeV22> {
    Some(match code {
        CostIssueCodeV4::MissingUsage => return None,
        CostIssueCodeV4::MissingPrice => PricingIssueCodeV22::MissingPrice,
        CostIssueCodeV4::UnknownSpec => PricingIssueCodeV22::UnknownSpec,
        CostIssueCodeV4::UnmatchedSpec => PricingIssueCodeV22::UnmatchedSpec,
        CostIssueCodeV4::TierBasisUnknown => PricingIssueCodeV22::TierBasisUnknown,
        CostIssueCodeV4::ImageQuantityConflict => PricingIssueCodeV22::ImageQuantityConflict,
        CostIssueCodeV4::Overflow => PricingIssueCodeV22::Overflow,
        CostIssueCodeV4::ComponentMismatch => PricingIssueCodeV22::ComponentMismatch,
        CostIssueCodeV4::MissingBinding => PricingIssueCodeV22::MissingBinding,
        CostIssueCodeV4::MissingFx => return None,
    })
}
pub(super) fn restore_spec(image: &ImageV22, names: &ImageSpecNamespacesV22) -> Option<ImageSpec> {
    let spec = image.spec.as_ref()?;
    let label = |value: &Option<ImageLabelV22>, namespace: &Option<String>| {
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
    mut body: NormalizedUsageV22,
    context: &FrozenOwnerPricingV22,
    pricing_at: i64,
    primary: bool,
    nonfinal: bool,
) -> Result<RatedOwner, PricingV22Error> {
    if body.usage.len() > MAX_QUANTITIES_PER_COMPONENT
        || body.images.len() > MAX_IMAGE_RESULTS_PER_COMPONENT
        || body.usage.iter().any(|q| q.price.is_some())
        || body.images.iter().any(|i| i.price.is_some())
    {
        return Err(PricingV22Error::InvalidContext(
            "input must be unpriced, bounded observations",
        ));
    }
    for issue in &context.0.dispatch_issues {
        push(&mut body.issues, issue.clone());
    }
    let Some(card) = &context.0.card else {
        push(
            &mut body.issues,
            pricing_issue(PricingIssueCodeV22::MissingBinding),
        );
        let flags = body.issues.iter().fold(1, |flags, i| {
            flags
                | match i.code {
                    PricingIssueCodeV22::UnknownSpec
                    | PricingIssueCodeV22::TierBasisUnknown
                    | PricingIssueCodeV22::ImageQuantityConflict => 2,
                    _ => 0,
                }
        });
        return Ok(RatedOwner {
            body,
            charge: None,
            amount: None,
            status: PricingStatusV22::Unrated,
            flags,
        });
    };
    let (_, profile) = card
        .pricing
        .selected_profile(card.schedule.as_ref().map(|s| s.matched))
        .map_err(|_| PricingV22Error::InvalidContext("selected price branch"))?;
    let has_price = |q: &UsageV22| {
        profile.base.items.iter().any(|i| {
            i.selector
                == PriceSelectorV2::Usage {
                    key: mapped_key(q, profile, context.0.token_contract),
                }
        })
    };
    // An aggregate and its partitions are alternative representations of one
    // billable quantity. Follow the non-overlapping price shape, never both.
    let selected = (0..body.usage.len())
        .filter(|&i| {
            let q = &body.usage[i];
            if q.accounting_role != Some(BillingUsageRoleV22::Chargeable) {
                return true;
            }
            !body.usage.iter().enumerate().any(|(j, p)| {
                j != i
                    && p.accounting_role == Some(BillingUsageRoleV22::Chargeable)
                    && same_axis(q, p)
                    && has_price(p)
                    && {
                        let qm = quantity_mask_v22(q);
                        let pm = quantity_mask_v22(p);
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
        if q.accounting_role == Some(BillingUsageRoleV22::Chargeable) {
            if nonfinal {
                push(
                    &mut q.issues,
                    pricing_issue(PricingIssueCodeV22::UsageConflict),
                );
            }
            if q.unknown_reason.is_some()
                || q.issues.iter().any(|i| {
                    i.code == PricingIssueCodeV22::UsageConflict
                        || i.code == PricingIssueCodeV22::ImageQuantityConflict
                })
            {
                flags |= 2;
            }
        }
        let k = mapped_key(q, profile, context.0.token_contract);
        if mapping.insert(k, i).is_some() {
            return Err(PricingV22Error::InvalidContext(
                "price dimension alias collision",
            ));
        }
        let value = if let Some(n) = q.quantity {
            UsageQuantityValue::Known {
                quantity: n.get() as u64,
                source: q
                    .source
                    .ok_or(PricingV22Error::InvalidContext("missing quantity source"))?,
            }
        } else {
            UsageQuantityValue::Unknown {
                reason: q
                    .unknown_reason
                    .ok_or(PricingV22Error::InvalidContext("missing quantity state"))?,
            }
        };
        quantities.push(UsageQuantity {
            key: k,
            value,
            accounting_role: match q.accounting_role {
                Some(BillingUsageRoleV22::Chargeable) => UsageAccountingRole::Chargeable,
                Some(BillingUsageRoleV22::Detail) => UsageAccountingRole::Detail,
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
        MoneyCurrencyV22::Usd => "USD",
        MoneyCurrencyV22::Cny => "CNY",
    })
    .expect("closed currency");
    let calculation = calculate_price_v5(PriceCalculationInputV5 {
        currency: &currency,
        pricing: &card.pricing,
        schedule_match: card.schedule.as_ref().map(|s| s.matched),
        scene: context.0.scene,
        primary,
        quantities: &quantities,
        image_results: &images,
        pricing_at,
        adjustment_factor_ppm: context
            .0
            .adjustment
            .as_ref()
            .map(|a| i64::from(a.factor_ppm)),
    })
    .map_err(|_| PricingV22Error::InvalidContext("V5 calculation input"))?;
    let mut charge = None;
    for line in &calculation.lines {
        match line.selector {
            PriceSelectorV2::RequestCount => {
                charge = Some(RequestChargeV22 {
                    unit_amount_picos: NonnegativeV22::try_new(line.unit_amount_picos)
                        .expect("unit price"),
                    amount_picos: NonnegativeV22::try_new(line.amount_picos).expect("line amount"),
                    issues: vec![],
                })
            }
            PriceSelectorV2::Usage { key } => {
                if let Some(id) = &line.image_result_native_id {
                    let image = body
                        .images
                        .iter_mut()
                        .find(|i| &i.result_id == id)
                        .ok_or(PricingV22Error::InvalidContext("priced image identity"))?;
                    if image.price.is_some() {
                        return Err(PricingV22Error::InvalidContext("duplicate image price"));
                    }
                    image.price = Some(price(line.unit_amount_picos, line.amount_picos));
                } else {
                    let &i = mapping
                        .get(&key)
                        .ok_or(PricingV22Error::InvalidContext("priced quantity identity"))?;
                    body.usage[i].price = Some(price(line.unit_amount_picos, line.amount_picos));
                }
            }
        }
    }
    for raw in &calculation.issues {
        if raw.code == CostIssueCodeV4::MissingUsage {
            flags |= 2;
            continue;
        }
        let Some(code) = map_issue(raw.code) else {
            return Err(PricingV22Error::InvalidContext("unsupported pricing issue"));
        };
        let mut localized = false;
        if matches!(
            code,
            PricingIssueCodeV22::UnknownSpec | PricingIssueCodeV22::UnmatchedSpec
        ) && raw.selector
            == Some(PriceSelectorV2::Usage {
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
                    PriceSelectorV2::Usage {
                        key: IMAGE_OUTPUT_FINAL,
                    },
                    calculation.tier_basis_quantity,
                    specs[i].as_ref(),
                );
                if matches!(
                    (code, selected),
                    (
                        PricingIssueCodeV22::UnknownSpec,
                        Err(PriceSelectionError::UnknownSpec)
                    ) | (
                        PricingIssueCodeV22::UnmatchedSpec,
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
                Some(PriceSelectorV2::Usage { key }) if mapping.contains_key(&key) => push(
                    &mut body.usage[*mapping.get(&key).unwrap()].issues,
                    pricing_issue(code),
                ),
                Some(PriceSelectorV2::RequestCount) if charge.is_some() => {
                    push(&mut charge.as_mut().unwrap().issues, pricing_issue(code))
                }
                selector => {
                    let mut issue = pricing_issue(code);
                    if let Some(PriceSelectorV2::Usage { key: k }) = selector {
                        issue.selector = Some(UsageDimensionV22 {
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
            PricingIssueCodeV22::MissingBinding
            | PricingIssueCodeV22::MissingPrice
            | PricingIssueCodeV22::UnmatchedSpec => flags |= 1,
            PricingIssueCodeV22::TierBasisUnknown
            | PricingIssueCodeV22::UnknownSpec
            | PricingIssueCodeV22::ImageQuantityConflict => flags |= 2,
            _ => {}
        }
    }
    let mut status = match calculation.coverage {
        PriceCalculationCoverage::Complete => PricingStatusV22::Rated,
        PriceCalculationCoverage::Partial => PricingStatusV22::PartiallyRated,
        PriceCalculationCoverage::Unknown => PricingStatusV22::Unrated,
        PriceCalculationCoverage::Failed => PricingStatusV22::RatingFailed,
    };
    if status == PricingStatusV22::Rated && (flags != 0 || !context.0.dispatch_issues.is_empty()) {
        status = PricingStatusV22::PartiallyRated;
    }
    if body.issues.len()
        + body.usage.iter().map(|q| q.issues.len()).sum::<usize>()
        + body.images.iter().map(|i| i.issues.len()).sum::<usize>()
        + charge.as_ref().map_or(0, |c| c.issues.len())
        > MAX_PRICING_ISSUES_V22
    {
        return Err(PricingV22Error::InvalidContext("pricing issue bound"));
    }
    Ok(RatedOwner {
        body,
        charge,
        amount: calculation.adjusted_amount_picos,
        status,
        flags,
    })
}
