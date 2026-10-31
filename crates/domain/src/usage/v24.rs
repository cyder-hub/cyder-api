//! Price-independent ordinary owner quantities. Unknown is zero with a cleared known bit.
use super::v2::{UsageCache, UsageDirection, UsageMeasure};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedOwnerUsageV24 {
    pub(crate) body: super::v22::NormalizedUsageV22,
    pub(crate) summary: OwnerUsageSummaryV24,
    pub(crate) identity: super::v2::UsageComponentIdentity,
    pub(crate) producer_profile: super::v2::UsageProducerProfileV2,
}
impl NormalizedOwnerUsageV24 {
    pub fn body(&self) -> &super::v22::NormalizedUsageV22 {
        &self.body
    }
    pub fn summary(&self) -> OwnerUsageSummaryV24 {
        self.summary
    }
    pub fn identity(&self) -> &super::v2::UsageComponentIdentity {
        &self.identity
    }
    pub fn producer_profile(&self) -> super::v2::UsageProducerProfileV2 {
        self.producer_profile
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedRequestUsageV24 {
    pub(crate) primary: Option<NormalizedOwnerUsageV24>,
    pub(crate) tools: Vec<NormalizedOwnerUsageV24>,
    pub(crate) status: Option<UsageStatusV22>,
}
impl NormalizedRequestUsageV24 {
    pub fn primary(&self) -> Option<&NormalizedOwnerUsageV24> {
        self.primary.as_ref()
    }
    pub fn tools(&self) -> &[NormalizedOwnerUsageV24] {
        &self.tools
    }
    pub fn status(&self) -> Option<UsageStatusV22> {
        self.status
    }
}

/// The producer has already removed configured-but-unexecuted tools. No placeholder is created here.
pub fn normalize_request_usage_v24(
    fact: &super::v2::RequestUsageFact,
) -> Result<NormalizedRequestUsageV24, EvidenceV24Error> {
    use super::v2::{UsageComponentRole, UsageFactApplicability, UsageFactFinality};
    if fact.applicability() == UsageFactApplicability::NotApplicable {
        return Ok(NormalizedRequestUsageV24::default());
    }
    let mut result = NormalizedRequestUsageV24::default();
    for component in fact.components() {
        let (body, status) = super::v22::normalize_owner_observation(component, fact)?;
        let summary = summarize_owner_usage_v24(body.usage(), Some(status))?;
        let normalized = NormalizedOwnerUsageV24 {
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
                .all(|owner| owner.summary.flags.status() == Some(UsageStatusV22::NonFinal))
        {
            UsageStatusV22::NonFinal
        } else if std::iter::once(primary)
            .chain(&result.tools)
            .any(|owner| owner.summary.flags.status() != Some(UsageStatusV22::FinalComplete))
        {
            UsageStatusV22::FinalPartial
        } else {
            UsageStatusV22::FinalComplete
        },
    );
    Ok(result)
}
use crate::request_evidence::{
    v22::*,
    v24::{EvidenceV24Error, UsageFlagsV24, invalid},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum UsageQuantityV24 {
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
pub struct OwnerUsageSummaryV24 {
    pub flags: UsageFlagsV24,
    /// lower/input/output/uncached/read/write/input-images/output-images.
    pub values: [NonnegativeV22; 8],
}
impl Default for OwnerUsageSummaryV24 {
    fn default() -> Self {
        Self {
            flags: UsageFlagsV24::default(),
            values: [NonnegativeV22::try_new(0).unwrap(); 8],
        }
    }
}
impl OwnerUsageSummaryV24 {
    pub fn known(self, quantity: UsageQuantityV24) -> Option<u64> {
        let index = quantity as usize;
        self.flags
            .known(index)
            .then_some(self.values[index].get() as u64)
    }
    pub fn validate(self, tool: bool) -> Result<(), EvidenceV24Error> {
        self.flags.validate_location(tool)?;
        for (index, value) in self.values.iter().enumerate() {
            if !self.flags.known(index) && value.get() != 0 {
                return Err(invalid("usage", "unknown quantity must store zero"));
            }
        }
        let f = self.flags;
        if f.status().is_none()
            && f.bits() & !(UsageFlagsV24::REQUEST_STATUS_MASK | UsageFlagsV24::CALL_COUNT_KNOWN)
                != 0
        {
            return Err(invalid(
                "usage",
                "absent owner usage has no quantities or eligibility",
            ));
        }
        if f.contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
            && (f.status() == Some(UsageStatusV22::NonFinal)
                || !f.known(UsageQuantityV24::Output as usize))
        {
            return Err(invalid("usage", "speed requires final complete output"));
        }
        if f.contains(UsageFlagsV24::CACHE_PAIR_COMPLETE)
            && (!f.contains(UsageFlagsV24::INPUT_APPLICABLE)
                || !f.known(UsageQuantityV24::Input as usize)
                || !f.known(UsageQuantityV24::CacheRead as usize)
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

/// Used at capture and upgrade boundaries only. Statistics read the resulting columns.
pub fn summarize_owner_usage_v24(
    usage: &[UsageV22],
    status: Option<UsageStatusV22>,
) -> Result<OwnerUsageSummaryV24, EvidenceV24Error> {
    let Some(status) = status else {
        if !usage.is_empty() {
            return Err(invalid("usage", "absent owner has observations"));
        }
        return Ok(OwnerUsageSummaryV24::default());
    };
    let summary = super::v22::summarize_billing_usage_v22(usage, status)?;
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
    let mut bits = UsageFlagsV24::default().with_status(Some(status)).bits();
    for (cache, index, applicable_bit) in [
        (UsageCache::Uncached, 3, UsageFlagsV24::CATEGORY_UNCACHED),
        (UsageCache::Read, 4, UsageFlagsV24::CATEGORY_READ),
        (UsageCache::Write, 5, UsageFlagsV24::CATEGORY_WRITE),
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
            super::v22::total(&selected, UsageMeasure::Token, UsageDirection::Input, false)?;
        if total.applicable {
            bits |= applicable_bit;
            values[index] = total
                .known
                .map(|n| {
                    i64::try_from(n)
                        .map_err(|_| invalid("usage", "category exceeds i64"))
                        .and_then(|n| NonnegativeV22::try_new(n).map_err(Into::into))
                })
                .transpose()?;
        }
    }
    let input = super::v22::total(usage, UsageMeasure::Token, UsageDirection::Input, false)?;
    let output = super::v22::total(usage, UsageMeasure::Token, UsageDirection::Output, false)?;
    if input.applicable {
        bits |= UsageFlagsV24::INPUT_APPLICABLE;
    }
    if output.applicable {
        bits |= UsageFlagsV24::CATEGORY_OUTPUT;
    }
    if input.complete && summary.known_cache_read_input_tokens.is_some() {
        bits |= UsageFlagsV24::CACHE_PAIR_COMPLETE;
    }
    if summary.primary_output_tokens.is_some() {
        bits |= UsageFlagsV24::SPEED_OUTPUT_COMPLETE;
    }
    for (index, value) in values.iter().enumerate() {
        if value.is_some() {
            bits |= UsageFlagsV24::known_bit(index);
        }
    }
    let result = OwnerUsageSummaryV24 {
        flags: UsageFlagsV24::try_new(bits)?,
        values: values.map(|n| n.unwrap_or_else(|| NonnegativeV22::try_new(0).unwrap())),
    };
    result.validate(false)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn q(direction: &str, cache: &str, quantity: Option<i64>, role: &str) -> UsageV22 {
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
        let known = summarize_owner_usage_v24(
            &[q("INPUT", "UNCACHED", Some(0), "CHARGEABLE")],
            Some(UsageStatusV22::FinalComplete),
        )
        .unwrap();
        let unknown = summarize_owner_usage_v24(
            &[q("INPUT", "UNCACHED", None, "CHARGEABLE")],
            Some(UsageStatusV22::FinalPartial),
        )
        .unwrap();
        assert_eq!(known.values, unknown.values);
        assert_eq!(known.known(UsageQuantityV24::Input), Some(0));
        assert_eq!(unknown.known(UsageQuantityV24::Input), None);
        assert!(unknown.flags.contains(UsageFlagsV24::INPUT_APPLICABLE));
        let detail = summarize_owner_usage_v24(
            &[q("INPUT", "UNCACHED", Some(99), "DETAIL")],
            Some(UsageStatusV22::FinalPartial),
        )
        .unwrap();
        assert_eq!(detail.known(UsageQuantityV24::Input), None);
        assert!(!detail.flags.contains(UsageFlagsV24::CATEGORY_UNCACHED));
        assert_eq!(detail.known(UsageQuantityV24::LowerBound), Some(0));
        let mut invalid = unknown;
        invalid.values[UsageQuantityV24::Input as usize] = NonnegativeV22::try_new(1).unwrap();
        assert!(invalid.validate(false).is_err());
    }
    #[test]
    fn authoritative_lower_bound_uses_independent_quantities_and_output_eligibility_is_final_only()
    {
        let mut aggregate = q("OUTPUT", "NOT_APPLICABLE", Some(100), "CHARGEABLE");
        aggregate.modality = super::super::v2::UsageModality::All;
        aggregate.purpose = super::super::v2::UsagePurpose::ProviderTotal;
        aggregate.accounting_role = None;
        let usage = vec![
            aggregate,
            q("OUTPUT", "NOT_APPLICABLE", Some(60), "CHARGEABLE"),
        ];
        let final_usage =
            summarize_owner_usage_v24(&usage, Some(UsageStatusV22::FinalPartial)).unwrap();
        assert_eq!(final_usage.known(UsageQuantityV24::Output), Some(100));
        assert_eq!(final_usage.known(UsageQuantityV24::LowerBound), Some(60));
        assert!(
            final_usage
                .flags
                .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
        );
        let nonfinal = summarize_owner_usage_v24(&usage, Some(UsageStatusV22::NonFinal)).unwrap();
        assert!(
            !nonfinal
                .flags
                .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
        );
    }
    #[test]
    fn input_cache_pair_uses_complete_input_and_read_without_inventing_missing_cache() {
        let usage = [
            q("INPUT", "UNCACHED", Some(90), "CHARGEABLE"),
            q("INPUT", "READ", Some(10), "CHARGEABLE"),
        ];
        let complete =
            summarize_owner_usage_v24(&usage, Some(UsageStatusV22::FinalComplete)).unwrap();
        assert_eq!(complete.known(UsageQuantityV24::Input), Some(100));
        assert!(complete.flags.contains(UsageFlagsV24::CACHE_PAIR_COMPLETE));
        let missing =
            summarize_owner_usage_v24(&usage[..1], Some(UsageStatusV22::FinalPartial)).unwrap();
        assert!(!missing.flags.contains(UsageFlagsV24::CACHE_PAIR_COMPLETE));
        for index in 0..8 {
            assert_eq!(UsageFlagsV24::known_bit(index), 1 << (index + 2));
        }
    }

    #[test]
    fn request_state_preserves_all_nonfinal_and_mixed_final_owner_semantics() {
        use super::super::v2::*;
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
                        UsageProducerProfileV2::HostedImageTool
                    } else {
                        UsageProducerProfileV2::OpenAiConversation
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
            let usage =
                normalize_request_usage_v24(&request.freeze(UsageFactFinality::Final).unwrap())
                    .unwrap();
            assert_eq!(
                usage.primary().unwrap().summary().flags.status(),
                Some(UsageStatusV22::NonFinal)
            );
            assert_eq!(
                usage.status(),
                Some(if final_tool {
                    UsageStatusV22::FinalPartial
                } else {
                    UsageStatusV22::NonFinal
                })
            );
        }
    }
}
