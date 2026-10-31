//! Price-independent terminal normalization for request format 22.
//!
//! V2 observations are transient producer evidence. This projection emits the
//! flat primary/optional-tool bodies and their query summaries together; no V2
//! graph, component identity, hash or second quantity snapshot is persisted.
use super::v2::*;
use crate::request_evidence::v22::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageSummaryV22 {
    pub usage_status: Option<UsageStatusV22>,
    pub known_token_lower_bound: Option<NonnegativeV22>,
    pub known_input_tokens: Option<NonnegativeV22>,
    pub known_cache_read_input_tokens: Option<NonnegativeV22>,
    pub known_output_tokens: Option<NonnegativeV22>,
    pub known_input_images: Option<NonnegativeV22>,
    pub known_output_images: Option<NonnegativeV22>,
    pub primary_output_tokens: Option<NonnegativeV22>,
}

/// Calculation result only. These collections move into billing_json directly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedUsageV22 {
    pub(crate) usage: Vec<UsageV22>,
    pub(crate) images: Vec<ImageV22>,
    pub(crate) issues: Vec<PricingIssueV22>,
}
impl NormalizedUsageV22 {
    pub fn usage(&self) -> &[UsageV22] {
        &self.usage
    }
    pub fn images(&self) -> &[ImageV22] {
        &self.images
    }
    pub fn issues(&self) -> &[PricingIssueV22] {
        &self.issues
    }
}

/// Producer quantities and their summaries cannot be edited by application
/// callers between normalization and rating.
/// ```compile_fail
/// let mut usage = cyder_domain::usage::v22::NormalizedRequestUsageV22::default();
/// usage.primary.usage.clear();
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedRequestUsageV22 {
    pub(crate) primary: NormalizedUsageV22,
    pub(crate) tool: Option<NormalizedUsageV22>,
    pub(crate) summary: UsageSummaryV22,
}
impl NormalizedRequestUsageV22 {
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV22Error> {
        let mut size = crate::request_evidence::v22::memory::OwnedBytesV22::new::<Self>();
        for owner in std::iter::once(&self.primary).chain(self.tool.iter()) {
            size.usages(&owner.usage)?;
            size.images(&owner.images)?;
            size.issues(&owner.issues)?;
        }
        Ok(size.finish())
    }
    pub fn primary(&self) -> &NormalizedUsageV22 {
        &self.primary
    }
    pub fn tool(&self) -> Option<&NormalizedUsageV22> {
        self.tool.as_ref()
    }
    pub fn summary(&self) -> &UsageSummaryV22 {
        &self.summary
    }
}

fn invalid(reason: &'static str) -> EvidenceV22Error {
    EvidenceV22Error {
        field: "usage normalization",
        reason,
    }
}
fn exact(value: u128) -> Result<NonnegativeV22, EvidenceV22Error> {
    NonnegativeV22::try_new(i64::try_from(value).map_err(|_| invalid("summary exceeds i64"))?)
}
fn checked_sum(values: impl IntoIterator<Item = u128>) -> Result<u128, EvidenceV22Error> {
    values.into_iter().try_fold(0u128, |sum, value| {
        sum.checked_add(value)
            .ok_or_else(|| invalid("quantity sum overflow"))
    })
}
fn issue(code: PricingIssueCodeV22) -> PricingIssueV22 {
    PricingIssueV22 {
        code,
        selector: None,
        at_dispatch: None,
    }
}
fn push_issue(issues: &mut Vec<PricingIssueV22>, code: PricingIssueCodeV22) {
    let value = issue(code);
    if !issues.contains(&value) {
        issues.push(value);
    }
}

/// Injective, byte-length-prefixed encoding of the entire producer identity.
/// Equal native IDs from different namespaces cannot alias. It is not an index.
pub fn image_result_id_v22(identity: &ImageResultIdentity) -> String {
    format!(
        "{}:{}{}",
        identity.namespace.as_str().len(),
        identity.namespace.as_str(),
        identity.native_id.as_str()
    )
}

fn image(result: &ImageResultFact) -> (ImageV22, bool) {
    let mut issues = Vec::new();
    let spec = result.spec.as_ref().and_then(|s| {
        let dimensions = match (&s.width, &s.height) {
            (Some(w), Some(h)) if w.source == h.source && w.value > 0 && h.value > 0 => {
                Some(ImageDimensionsV22 {
                    width: w.value,
                    height: h.value,
                    source: w.source,
                })
            }
            (None, None) => None,
            _ => {
                push_issue(&mut issues, PricingIssueCodeV22::UsageConflict);
                None
            }
        };
        let label = |v: &NamespacedImageSpecValue| ImageLabelV22 {
            value: v.value.as_str().to_owned(),
            source: v.source,
        };
        let spec = ImageSpecV22 {
            dimensions,
            resolution: s.resolution_tier.as_ref().map(label),
            quality: s.quality.as_ref().map(label),
        };
        (spec != ImageSpecV22::default()).then_some(spec)
    });
    let conflict = !issues.is_empty();
    (
        ImageV22 {
            result_id: image_result_id_v22(&result.identity),
            result_class: result.class,
            source: result.source,
            downstream_materialized: result.downstream_materialized,
            spec,
            price: None,
            issues,
        },
        conflict,
    )
}

// Six finite atoms: text/image crossed with uncached/read/write. Output has
// only text/image. Masks let us detect crossing aggregates as well as simple
// parent/detail relationships without guessing a missing partition.
fn mask(q: &UsageV22) -> u8 {
    if q.measure == UsageMeasure::Image {
        return match q.purpose {
            UsagePurpose::MaskImage => 2,
            UsagePurpose::ReferenceImage => 1,
            _ => 3,
        };
    }
    let modalities: &[u8] = match q.modality {
        UsageModality::All => &[0, 1],
        UsageModality::Text => &[0],
        UsageModality::Image => &[1],
    };
    let caches: &[u8] = if q.direction == UsageDirection::Input {
        match q.cache_kind {
            UsageCache::Uncached => &[0],
            UsageCache::Read => &[1],
            UsageCache::Write => &[2],
            UsageCache::Aggregate | UsageCache::NotApplicable => &[0, 1, 2],
        }
    } else {
        &[0]
    };
    modalities
        .iter()
        .flat_map(|m| caches.iter().map(move |c| 1 << (m * 3 + c)))
        .fold(0, |a, b| a | b)
}
fn contains(parent: u8, child: u8) -> bool {
    parent & child == child
}
fn priority(q: &UsageV22) -> (u32, bool, bool) {
    (
        mask(q).count_ones(),
        matches!(
            q.source,
            Some(UsageQuantitySource::ProviderReported | UsageQuantitySource::ContractGuaranteed)
        ),
        q.purpose == UsagePurpose::ProviderTotal,
    )
}

#[derive(Default)]
pub(super) struct Total {
    pub known: Option<u128>,
    pub applicable: bool,
    pub complete: bool,
    pub conflict: bool,
}

/// Select disjoint known roots; a broad disclosed total wins over its children.
/// DETAIL is used only for containment checks, never as an additive quantity.
pub(super) fn total(
    usage: &[UsageV22],
    measure: UsageMeasure,
    direction: UsageDirection,
    independent_only: bool,
) -> Result<Total, EvidenceV22Error> {
    let entries = usage
        .iter()
        .filter(|q| q.measure == measure && q.direction == direction)
        .collect::<Vec<_>>();
    let mut candidates = entries
        .iter()
        .copied()
        .filter(|q| {
            q.accounting_role != Some(BillingUsageRoleV22::Detail)
                && (!independent_only || q.accounting_role == Some(BillingUsageRoleV22::Chargeable))
        })
        .collect::<Vec<_>>();
    let applicable = !candidates.is_empty();
    candidates.sort_by_key(|q| std::cmp::Reverse(priority(q)));
    let mut roots: Vec<&UsageV22> = Vec::new();
    let mut conflict = entries.iter().any(|q| {
        q.issues
            .iter()
            .any(|i| i.code == PricingIssueCodeV22::UsageConflict)
    });
    for q in candidates.iter().copied().filter(|q| q.quantity.is_some()) {
        if let Some(parent) = roots.iter().copied().find(|r| mask(r) & mask(q) != 0) {
            if !contains(mask(parent), mask(q)) {
                // Crossing aggregates overlap but neither contains the other.
                // Keep the preferred root as a lower bound; summing overlaps
                // would double count. The evidence remains in the JSON.
                conflict = true;
            } else if q.quantity > parent.quantity
                || mask(q) == mask(parent) && q.quantity != parent.quantity
            {
                conflict = true;
            }
        } else {
            roots.push(q);
        }
    }
    // Each root is compared with a disjoint, fully covering set of children.
    for root in &roots {
        let mut children = candidates
            .iter()
            .copied()
            .filter(|q| {
                q.quantity.is_some() && mask(q) != mask(root) && contains(mask(root), mask(q))
            })
            .collect::<Vec<_>>();
        children.sort_by_key(|q| std::cmp::Reverse(priority(q)));
        let mut covered = 0;
        let mut sum = 0u128;
        for q in children {
            if covered & mask(q) == 0 {
                covered |= mask(q);
                sum = sum
                    .checked_add(q.quantity.unwrap().get() as u128)
                    .ok_or_else(|| invalid("partition sum overflow"))?;
            }
        }
        if sum > root.quantity.unwrap().get() as u128
            || covered == mask(root) && sum != root.quantity.unwrap().get() as u128
        {
            conflict = true;
        }
        let mut detail_covered = 0;
        let mut detail_sum = 0u128;
        for q in &entries {
            if q.accounting_role == Some(BillingUsageRoleV22::Detail)
                && contains(mask(root), mask(q))
            {
                if q.quantity > root.quantity {
                    conflict = true;
                }
                if let Some(value) = q.quantity
                    && detail_covered & mask(q) == 0
                {
                    detail_covered |= mask(q);
                    detail_sum = detail_sum
                        .checked_add(value.get() as u128)
                        .ok_or_else(|| invalid("detail sum overflow"))?;
                }
            }
        }
        if detail_sum > root.quantity.unwrap().get() as u128 {
            conflict = true;
        }
    }
    let complete = applicable
        && !conflict
        && candidates.iter().all(|q| {
            q.quantity.is_some()
                || q.unknown_reason.is_some_and(|r| {
                    matches!(
                        r,
                        UsageUnknownReason::NotObserved
                            | UsageUnknownReason::MissingPartitionMember
                    ) && roots.iter().any(|p| contains(mask(p), mask(q)))
                })
        });
    Ok(Total {
        known: if roots.is_empty() {
            None
        } else {
            Some(checked_sum(
                roots.iter().map(|q| q.quantity.unwrap().get() as u128),
            )?)
        },
        applicable,
        complete,
        conflict,
    })
}

struct OwnerTotals {
    input: Total,
    output: Total,
    cache_read: Option<u128>,
    input_images: Total,
    output_images: Total,
    lower: u128,
}

fn owner(
    component: &UsageComponent,
    fact: &RequestUsageFact,
) -> Result<(NormalizedUsageV22, OwnerTotals, bool), EvidenceV22Error> {
    let mut normalized = NormalizedUsageV22::default();
    let mut dimensions = BTreeSet::new();
    for q in component.quantities() {
        if q.value == UsageQuantityValue::NotApplicable {
            continue;
        }
        let (quantity, source, unknown_reason) = match q.value {
            UsageQuantityValue::Known { quantity, source } => {
                (Some(exact(quantity as u128)?), Some(source), None)
            }
            UsageQuantityValue::Unknown { reason } => (None, None, Some(reason)),
            UsageQuantityValue::NotApplicable => unreachable!(),
        };
        let mut row = UsageV22 {
            measure: q.key.measure,
            direction: q.key.direction,
            modality: q.key.modality,
            cache_kind: q.key.cache,
            purpose: q.key.purpose,
            accounting_role: match q.accounting_role {
                UsageAccountingRole::Chargeable => Some(BillingUsageRoleV22::Chargeable),
                UsageAccountingRole::Detail => Some(BillingUsageRoleV22::Detail),
                UsageAccountingRole::ReconciliationTotal => None,
            },
            quantity,
            source,
            unknown_reason,
            price: None,
            issues: Vec::new(),
        };
        if !dimensions.insert(row.dimension()) {
            return Err(invalid("scope collision in terminal quantity"));
        }
        if matches!(
            unknown_reason,
            Some(
                UsageUnknownReason::ConflictingObservation
                    | UsageUnknownReason::SnapshotRegression
                    | UsageUnknownReason::ArithmeticOverflow
            )
        ) {
            push_issue(&mut row.issues, PricingIssueCodeV22::UsageConflict);
        }
        normalized.usage.push(row);
    }
    let mut partial = component.finality() != UsageFactFinality::Final
        || normalized.usage.iter().any(|q| q.unknown_reason.is_some());
    for result in component
        .image_results()
        .iter()
        .filter(|r| r.upstream_produced)
    {
        let (image, conflict) = image(result);
        partial |= conflict;
        normalized.images.push(image);
    }
    for observation_issue in fact
        .issues()
        .iter()
        .filter(|i| i.component_id == component.identity().component_id)
    {
        partial = true;
        if let Some(key) = observation_issue.quantity_key {
            if let Some(q) = normalized.usage.iter_mut().find(|q| {
                q.measure == key.measure
                    && q.direction == key.direction
                    && q.modality == key.modality
                    && q.cache_kind == key.cache
                    && q.purpose == key.purpose
            }) {
                push_issue(&mut q.issues, PricingIssueCodeV22::UsageConflict);
                continue;
            }
        }
        push_issue(&mut normalized.issues, PricingIssueCodeV22::UsageConflict);
    }
    let input = total(
        &normalized.usage,
        UsageMeasure::Token,
        UsageDirection::Input,
        false,
    )?;
    let output = total(
        &normalized.usage,
        UsageMeasure::Token,
        UsageDirection::Output,
        false,
    )?;
    let input_images = total(
        &normalized.usage,
        UsageMeasure::Image,
        UsageDirection::Input,
        false,
    )?;
    let output_images = total(
        &normalized.usage,
        UsageMeasure::Image,
        UsageDirection::Output,
        false,
    )?;
    for (measure, direction, t) in [
        (UsageMeasure::Token, UsageDirection::Input, &input),
        (UsageMeasure::Token, UsageDirection::Output, &output),
        (UsageMeasure::Image, UsageDirection::Input, &input_images),
        (UsageMeasure::Image, UsageDirection::Output, &output_images),
    ] {
        if t.conflict {
            partial = true;
            for q in normalized
                .usage
                .iter_mut()
                .filter(|q| q.measure == measure && q.direction == direction)
            {
                push_issue(&mut q.issues, PricingIssueCodeV22::UsageConflict);
            }
        }
    }
    if !normalized.images.is_empty()
        && let Some(count) = output_images.known
    {
        let actual = component
            .image_results()
            .iter()
            .filter(|r| r.class == ImageResultClass::Final && r.upstream_produced)
            .count() as u128;
        if count != actual {
            partial = true;
            for q in normalized.usage.iter_mut().filter(|q| {
                q.measure == UsageMeasure::Image
                    && q.direction == UsageDirection::Output
                    && q.purpose == UsagePurpose::FinalImage
            }) {
                push_issue(&mut q.issues, PricingIssueCodeV22::ImageQuantityConflict);
            }
        }
    }
    let read = normalized
        .usage
        .iter()
        .filter(|q| {
            q.measure == UsageMeasure::Token
                && q.direction == UsageDirection::Input
                && q.cache_kind == UsageCache::Read
        })
        .cloned()
        .collect::<Vec<_>>();
    let read_total = total(&read, UsageMeasure::Token, UsageDirection::Input, false)?;
    let cache_read = if input.complete && !read_total.conflict && read_total.complete {
        read_total.known
    } else {
        None
    };
    let lower = checked_sum([
        total(
            &normalized.usage,
            UsageMeasure::Token,
            UsageDirection::Input,
            true,
        )?
        .known
        .unwrap_or(0),
        total(
            &normalized.usage,
            UsageMeasure::Token,
            UsageDirection::Output,
            true,
        )?
        .known
        .unwrap_or(0),
    ])?;
    Ok((
        normalized,
        OwnerTotals {
            input,
            output,
            cache_read,
            input_images,
            output_images,
            lower,
        },
        partial,
    ))
}

pub(super) fn normalize_owner_observation(
    component: &UsageComponent,
    fact: &RequestUsageFact,
) -> Result<(NormalizedUsageV22, UsageStatusV22), EvidenceV22Error> {
    let (body, _, partial) = owner(component, fact)?;
    let status = if component.finality() != UsageFactFinality::Final {
        UsageStatusV22::NonFinal
    } else if partial {
        UsageStatusV22::FinalPartial
    } else {
        UsageStatusV22::FinalComplete
    };
    Ok((body, status))
}

/// Pricing tiers use the same reconciled input as query summaries, but require
/// the complete quantity rather than a known lower bound.
pub(crate) fn pricing_input_total_v22(usage: &[UsageV22]) -> Result<Option<u64>, EvidenceV22Error> {
    let t = total(usage, UsageMeasure::Token, UsageDirection::Input, false)?;
    let known = t.known.map(exact).transpose()?;
    Ok(if t.complete {
        known.map(|n| n.get() as u64)
    } else {
        None
    })
}

pub(crate) fn quantity_mask_v22(usage: &UsageV22) -> u8 {
    mask(usage)
}

/// Reconcile a selected saved owner body with the same rules as its Writer.
/// Prices and current configuration do not participate in these quantities.
pub fn summarize_billing_usage_v22(
    usage: &[UsageV22],
    status: UsageStatusV22,
) -> Result<UsageSummaryV22, EvidenceV22Error> {
    let input = total(usage, UsageMeasure::Token, UsageDirection::Input, false)?;
    let output = total(usage, UsageMeasure::Token, UsageDirection::Output, false)?;
    let input_images = total(usage, UsageMeasure::Image, UsageDirection::Input, false)?;
    let output_images = total(usage, UsageMeasure::Image, UsageDirection::Output, false)?;
    let read = usage
        .iter()
        .filter(|q| {
            q.measure == UsageMeasure::Token
                && q.direction == UsageDirection::Input
                && q.cache_kind == UsageCache::Read
        })
        .cloned()
        .collect::<Vec<_>>();
    let read = total(&read, UsageMeasure::Token, UsageDirection::Input, false)?;
    let lower = checked_sum([
        total(usage, UsageMeasure::Token, UsageDirection::Input, true)?
            .known
            .unwrap_or(0),
        total(usage, UsageMeasure::Token, UsageDirection::Output, true)?
            .known
            .unwrap_or(0),
    ])?;
    Ok(UsageSummaryV22 {
        usage_status: Some(status),
        known_token_lower_bound: Some(exact(lower)?),
        known_input_tokens: input.known.map(exact).transpose()?,
        known_cache_read_input_tokens: if input.complete && read.complete && !read.conflict {
            read.known.map(exact).transpose()?
        } else {
            None
        },
        known_output_tokens: output.known.map(exact).transpose()?,
        known_input_images: input_images.known.map(exact).transpose()?,
        known_output_images: output_images.known.map(exact).transpose()?,
        primary_output_tokens: if status != UsageStatusV22::NonFinal && output.complete {
            output.known.map(exact).transpose()?
        } else {
            None
        },
    })
}

pub fn billing_quantity_total_v22(
    usage: &[UsageV22],
    measure: UsageMeasure,
    direction: UsageDirection,
) -> Result<Option<NonnegativeV22>, EvidenceV22Error> {
    total(usage, measure, direction, false)?
        .known
        .map(exact)
        .transpose()
}

/// One sealed producer snapshot supplies both detail and summary values. A
/// configured tool is absent unless the projection supplied actual evidence.
pub fn normalize_request_usage_v22(
    fact: &RequestUsageFact,
) -> Result<NormalizedRequestUsageV22, EvidenceV22Error> {
    if fact.applicability() == UsageFactApplicability::NotApplicable {
        return Ok(NormalizedRequestUsageV22::default());
    }
    let primary = fact
        .components()
        .iter()
        .find(|c| c.identity().role == UsageComponentRole::Primary)
        .ok_or_else(|| invalid("primary observation missing"))?;
    let tools = fact
        .components()
        .iter()
        .filter(|c| c.identity().role == UsageComponentRole::HostedImageTool)
        .collect::<Vec<_>>();
    if tools.len() > 1 || fact.components().len() != 1 + tools.len() {
        return Err(invalid("exactly one primary and at most one tool"));
    }
    let (primary_body, primary_totals, mut partial) = owner(primary, fact)?;
    let primary_output_tokens =
        if primary.finality() == UsageFactFinality::Final && primary_totals.output.complete {
            primary_totals.output.known.map(exact).transpose()?
        } else {
            None
        };
    let mut totals = vec![primary_totals];
    let tool = if let Some(component) = tools.first() {
        let (body, quantities, p) = owner(component, fact)?;
        partial |= p;
        totals.push(quantities);
        Some(body)
    } else {
        None
    };
    let sum = |select: fn(&OwnerTotals) -> Option<u128>| -> Result<Option<NonnegativeV22>, EvidenceV22Error> {
        let values = totals.iter().filter_map(select).collect::<Vec<_>>();
        if values.is_empty() { Ok(None) } else { exact(checked_sum(values)?).map(Some) }
    };
    // A missing cache observation must not become a known zero or a falsely
    // complete numerator. Owners with no Token input have no cache denominator.
    let cache_complete = totals
        .iter()
        .all(|t| !t.input.applicable || t.input.complete && t.cache_read.is_some());
    let status = if fact.finality() != UsageFactFinality::Final
        || fact
            .components()
            .iter()
            .all(|c| c.finality() != UsageFactFinality::Final)
    {
        UsageStatusV22::NonFinal
    } else if partial {
        UsageStatusV22::FinalPartial
    } else {
        UsageStatusV22::FinalComplete
    };
    let summary = UsageSummaryV22 {
        usage_status: Some(status),
        known_token_lower_bound: Some(exact(checked_sum(totals.iter().map(|t| t.lower))?)?),
        known_input_tokens: sum(|t| t.input.known)?,
        known_cache_read_input_tokens: if cache_complete {
            sum(|t| t.cache_read)?
        } else {
            None
        },
        known_output_tokens: sum(|t| t.output.known)?,
        known_input_images: sum(|t| t.input_images.known)?,
        known_output_images: sum(|t| t.output_images.known)?,
        primary_output_tokens,
    };
    Ok(NormalizedRequestUsageV22 {
        primary: primary_body,
        tool,
        summary,
    })
}

#[cfg(test)]
mod tests;
