//! Price-independent ordinary owner quantities. Unknown is zero with a cleared known bit.
use super::observation::{UsageCache, UsageDirection, UsageMeasure};
use crate::request_evidence::facts::UsageFlags;
use crate::request_evidence::facts::{BillingUsage, EvidenceError, Nonnegative, UsageStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedOwnerUsage {
    pub(crate) body: super::reconcile::OwnerBillingUsage,
    pub(crate) summary: OwnerUsageSummary,
    pub(crate) identity: super::observation::UsageComponentIdentity,
    pub(crate) producer_profile: super::observation::UsageProducerProfile,
}
impl NormalizedOwnerUsage {
    pub fn body(&self) -> &super::reconcile::OwnerBillingUsage {
        &self.body
    }
    pub fn summary(&self) -> OwnerUsageSummary {
        self.summary
    }
    pub fn identity(&self) -> &super::observation::UsageComponentIdentity {
        &self.identity
    }
    pub fn producer_profile(&self) -> super::observation::UsageProducerProfile {
        self.producer_profile
    }
}
/// Application callers cannot edit reconciled producer quantities before rating.
/// ```compile_fail
/// let mut usage = cyder_domain::usage::owners::NormalizedRequestUsage::default();
/// usage.primary.as_mut().unwrap().body.usage.clear();
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedRequestUsage {
    pub(crate) primary: Option<NormalizedOwnerUsage>,
    pub(crate) tools: Vec<NormalizedOwnerUsage>,
    pub(crate) status: Option<UsageStatus>,
}
impl NormalizedRequestUsage {
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceError> {
        let mut size = crate::request_evidence::facts::OwnedBytes::new::<Self>();
        size.vec(&self.tools)?;
        for owner in self.primary.iter().chain(&self.tools) {
            size.usages(&owner.body.usage)?;
            size.images(&owner.body.images)?;
            size.issues(&owner.body.issues)?;
            size.add(owner.identity.public_name.allocated_bytes())?;
            size.add(owner.identity.upstream_model_name.allocated_bytes())?;
        }
        Ok(size.finish())
    }
    pub fn primary(&self) -> Option<&NormalizedOwnerUsage> {
        self.primary.as_ref()
    }
    pub fn tools(&self) -> &[NormalizedOwnerUsage] {
        &self.tools
    }
    pub fn status(&self) -> Option<UsageStatus> {
        self.status
    }
}

/// The producer has already removed configured-but-unexecuted tools. No placeholder is created here.
pub fn normalize_request_usage(
    fact: &super::observation::RequestUsageFact,
) -> Result<NormalizedRequestUsage, EvidenceError> {
    use super::observation::{UsageComponentRole, UsageFactApplicability, UsageFactFinality};
    if fact.applicability() == UsageFactApplicability::NotApplicable {
        return Ok(NormalizedRequestUsage::default());
    }
    let mut result = NormalizedRequestUsage::default();
    for component in fact.components() {
        let (body, status) = super::reconcile::normalize_owner_observation(component, fact)?;
        let summary = summarize_owner_usage(body.usage(), Some(status))?;
        let normalized = NormalizedOwnerUsage {
            body,
            summary,
            identity: component.identity().clone(),
            producer_profile: component.producer_profile(),
        };
        match component.identity().role {
            UsageComponentRole::Primary if result.primary.is_none() => {
                result.primary = Some(normalized)
            }
            UsageComponentRole::HostedImageTool => result.tools.push(normalized),
            _ => {
                return Err(invalid(
                    "usage",
                    "one primary and actual image tools required",
                ));
            }
        }
    }
    let primary = result
        .primary
        .as_ref()
        .ok_or_else(|| invalid("usage", "primary observation missing"))?;
    let owners = std::iter::once(primary).chain(&result.tools);
    result.status = Some(
        if fact.finality() != UsageFactFinality::Final
            || owners
                .clone()
                .all(|owner| owner.summary.flags.status() == Some(UsageStatus::NonFinal))
        {
            UsageStatus::NonFinal
        } else if std::iter::once(primary)
            .chain(&result.tools)
            .any(|owner| owner.summary.flags.status() != Some(UsageStatus::FinalComplete))
        {
            UsageStatus::FinalPartial
        } else {
            UsageStatus::FinalComplete
        },
    );
    Ok(result)
}
use crate::request_evidence::facts::invalid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum OwnerQuantity {
    LowerBound,
    Input,
    Output,
    Uncached,
    CacheRead,
    CacheWrite,
    InputImages,
    OutputImages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerUsageSummary {
    pub flags: UsageFlags,
    /// lower/input/output/uncached/read/write/input-images/output-images.
    pub values: [Nonnegative; 8],
}
impl Default for OwnerUsageSummary {
    fn default() -> Self {
        Self {
            flags: UsageFlags::default(),
            values: [Nonnegative::try_new(0).unwrap(); 8],
        }
    }
}
impl OwnerUsageSummary {
    pub fn known(self, quantity: OwnerQuantity) -> Option<u64> {
        let index = quantity as usize;
        self.flags
            .known(index)
            .then_some(self.values[index].get() as u64)
    }
    pub fn validate(self, tool: bool) -> Result<(), EvidenceError> {
        self.flags.validate_location(tool)?;
        for (index, value) in self.values.iter().enumerate() {
            if !self.flags.known(index) && value.get() != 0 {
                return Err(invalid("usage", "unknown quantity must store zero"));
            }
        }
        let f = self.flags;
        if f.status().is_none()
            && f.bits() & !(UsageFlags::REQUEST_STATUS_MASK | UsageFlags::CALL_COUNT_KNOWN) != 0
        {
            return Err(invalid(
                "usage",
                "absent owner usage has no quantities or eligibility",
            ));
        }
        if f.contains(UsageFlags::SPEED_OUTPUT_COMPLETE)
            && (f.status() == Some(UsageStatus::NonFinal)
                || !f.known(OwnerQuantity::Output as usize))
        {
            return Err(invalid("usage", "speed requires final complete output"));
        }
        if f.contains(UsageFlags::CACHE_PAIR_COMPLETE)
            && (!f.contains(UsageFlags::INPUT_APPLICABLE)
                || !f.known(OwnerQuantity::Input as usize)
                || !f.known(OwnerQuantity::CacheRead as usize)
                || self.values[4] > self.values[1])
        {
            return Err(invalid(
                "usage",
                "cache eligibility needs a complete input/read pair",
            ));
        }
        Ok(())
    }
}

/// Used when capturing a terminal fact. Statistics read the resulting columns.
pub fn summarize_owner_usage(
    usage: &[BillingUsage],
    status: Option<UsageStatus>,
) -> Result<OwnerUsageSummary, EvidenceError> {
    let Some(status) = status else {
        if !usage.is_empty() {
            return Err(invalid("usage", "absent owner has observations"));
        }
        return Ok(OwnerUsageSummary::default());
    };
    let summary = super::reconcile::summarize_billing_usage(usage, status)?;
    let mut values = [
        summary.known_token_lower_bound,
        summary.known_input_tokens,
        summary.known_output_tokens,
        None,
        None,
        None,
        summary.known_input_images,
        summary.known_output_images,
    ];
    let mut bits = UsageFlags::default().with_status(Some(status)).bits();
    for (cache, index, applicable_bit) in [
        (UsageCache::Uncached, 3, UsageFlags::CATEGORY_UNCACHED),
        (UsageCache::Read, 4, UsageFlags::CATEGORY_READ),
        (UsageCache::Write, 5, UsageFlags::CATEGORY_WRITE),
    ] {
        let selected = usage
            .iter()
            .filter(|q| {
                q.measure == UsageMeasure::Token
                    && q.direction == UsageDirection::Input
                    && q.cache_kind == cache
            })
            .cloned()
            .collect::<Vec<_>>();
        let total =
            super::reconcile::total(&selected, UsageMeasure::Token, UsageDirection::Input, false)?;
        if total.applicable {
            bits |= applicable_bit;
            values[index] = total
                .known
                .map(|n| {
                    i64::try_from(n)
                        .map_err(|_| invalid("usage", "category exceeds i64"))
                        .and_then(|n| Nonnegative::try_new(n).map_err(Into::into))
                })
                .transpose()?;
        }
    }
    let input = super::reconcile::total(usage, UsageMeasure::Token, UsageDirection::Input, false)?;
    let output =
        super::reconcile::total(usage, UsageMeasure::Token, UsageDirection::Output, false)?;
    if input.applicable {
        bits |= UsageFlags::INPUT_APPLICABLE;
    }
    if output.applicable {
        bits |= UsageFlags::CATEGORY_OUTPUT;
    }
    if input.complete && summary.known_cache_read_input_tokens.is_some() {
        bits |= UsageFlags::CACHE_PAIR_COMPLETE;
    }
    if summary.primary_output_tokens.is_some() {
        bits |= UsageFlags::SPEED_OUTPUT_COMPLETE;
    }
    for (index, value) in values.iter().enumerate() {
        if value.is_some() {
            bits |= UsageFlags::known_bit(index);
        }
    }
    let result = OwnerUsageSummary {
        flags: UsageFlags::try_new(bits)?,
        values: values.map(|n| n.unwrap_or_else(|| Nonnegative::try_new(0).unwrap())),
    };
    result.validate(false)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn q(direction: &str, cache: &str, quantity: Option<i64>, role: &str) -> BillingUsage {
        let mut value = json!({"measure":"TOKEN","direction":direction,"modality":"TEXT","cache_kind":cache,"purpose":"STANDARD","accounting_role":role});
        if let Some(n) = quantity {
            value["quantity"] = json!(n.to_string());
            value["source"] = json!("PROVIDER_REPORTED");
        } else {
            value["unknown_reason"] = json!("NOT_OBSERVED");
        }
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn known_zero_and_unknown_zero_are_distinct_and_detail_is_not_added() {
        let known = summarize_owner_usage(
            &[q("INPUT", "UNCACHED", Some(0), "CHARGEABLE")],
            Some(UsageStatus::FinalComplete),
        )
        .unwrap();
        let unknown = summarize_owner_usage(
            &[q("INPUT", "UNCACHED", None, "CHARGEABLE")],
            Some(UsageStatus::FinalPartial),
        )
        .unwrap();
        assert_eq!(known.values, unknown.values);
        assert_eq!(known.known(OwnerQuantity::Input), Some(0));
        assert_eq!(unknown.known(OwnerQuantity::Input), None);
        assert!(unknown.flags.contains(UsageFlags::INPUT_APPLICABLE));
        let detail = summarize_owner_usage(
            &[q("INPUT", "UNCACHED", Some(99), "DETAIL")],
            Some(UsageStatus::FinalPartial),
        )
        .unwrap();
        assert_eq!(detail.known(OwnerQuantity::Input), None);
        assert!(!detail.flags.contains(UsageFlags::CATEGORY_UNCACHED));
        assert_eq!(detail.known(OwnerQuantity::LowerBound), Some(0));
        let mut invalid = unknown;
        invalid.values[OwnerQuantity::Input as usize] = Nonnegative::try_new(1).unwrap();
        assert!(invalid.validate(false).is_err());
    }
    #[test]
    fn authoritative_lower_bound_uses_independent_quantities_and_output_eligibility_is_final_only()
    {
        let mut aggregate = q("OUTPUT", "NOT_APPLICABLE", Some(100), "CHARGEABLE");
        aggregate.modality = super::super::observation::UsageModality::All;
        aggregate.purpose = super::super::observation::UsagePurpose::ProviderTotal;
        aggregate.accounting_role = None;
        let usage = vec![
            aggregate,
            q("OUTPUT", "NOT_APPLICABLE", Some(60), "CHARGEABLE"),
        ];
        let final_usage = summarize_owner_usage(&usage, Some(UsageStatus::FinalPartial)).unwrap();
        assert_eq!(final_usage.known(OwnerQuantity::Output), Some(100));
        assert_eq!(final_usage.known(OwnerQuantity::LowerBound), Some(60));
        assert!(
            final_usage
                .flags
                .contains(UsageFlags::SPEED_OUTPUT_COMPLETE)
        );
        let nonfinal = summarize_owner_usage(&usage, Some(UsageStatus::NonFinal)).unwrap();
        assert!(!nonfinal.flags.contains(UsageFlags::SPEED_OUTPUT_COMPLETE));
    }
    #[test]
    fn input_cache_pair_uses_complete_input_and_read_without_inventing_missing_cache() {
        let usage = [
            q("INPUT", "UNCACHED", Some(90), "CHARGEABLE"),
            q("INPUT", "READ", Some(10), "CHARGEABLE"),
        ];
        let complete = summarize_owner_usage(&usage, Some(UsageStatus::FinalComplete)).unwrap();
        assert_eq!(complete.known(OwnerQuantity::Input), Some(100));
        assert!(complete.flags.contains(UsageFlags::CACHE_PAIR_COMPLETE));
        let missing = summarize_owner_usage(&usage[..1], Some(UsageStatus::FinalPartial)).unwrap();
        assert!(!missing.flags.contains(UsageFlags::CACHE_PAIR_COMPLETE));
        for index in 0..8 {
            assert_eq!(UsageFlags::known_bit(index), 1 << (index + 2));
        }
    }

    #[test]
    fn request_state_preserves_all_nonfinal_and_mixed_final_owner_semantics() {
        use super::super::observation::*;
        for final_tool in [false, true] {
            let mut request = RequestUsageObservation::default();
            for tool in [false, true] {
                let identity = UsageComponentIdentity::new(
                    if tool { 2 } else { 1 },
                    if tool {
                        UsageComponentRole::HostedImageTool
                    } else {
                        UsageComponentRole::Primary
                    },
                    if tool {
                        crate::model::BillingScene::HostedImageTool
                    } else {
                        crate::model::BillingScene::Conversation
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
                if tool {
                    component.observe_execution();
                    if final_tool {
                        component.observe_terminal();
                    }
                }
                request.add_component(component).unwrap();
            }
            let usage = normalize_request_usage(&request.freeze(UsageFactFinality::Final).unwrap())
                .unwrap();
            assert_eq!(
                usage.primary().unwrap().summary().flags.status(),
                Some(UsageStatus::NonFinal)
            );
            assert_eq!(
                usage.status(),
                Some(if final_tool {
                    UsageStatus::FinalPartial
                } else {
                    UsageStatus::NonFinal
                })
            );
        }
    }
}
