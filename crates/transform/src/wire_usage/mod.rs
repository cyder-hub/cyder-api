//! Transient provider-wire usage parsing state.
//!
//! These types describe values while decoding a provider response. They are
//! never persisted or rated; the server projects them into Usage component
//! observations before Evidence finalization.

mod meter;
mod observation;
mod profile;

pub use meter::*;
pub use observation::*;
pub use profile::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireFinality {
    Final,
    NonFinal,
}

pub fn usage_issue_reason(
    reason: WireIssueReason,
) -> cyder_domain::usage::observation::UsageIssueReason {
    use cyder_domain::usage::observation::UsageIssueReason;
    match reason {
        WireIssueReason::ArithmeticOverflow => UsageIssueReason::ArithmeticOverflow,
        WireIssueReason::ComponentConflict | WireIssueReason::MalformedValue => {
            UsageIssueReason::ConflictingObservation
        }
        WireIssueReason::SnapshotRegression => UsageIssueReason::SnapshotRegression,
        WireIssueReason::ExpectedFieldMissing | WireIssueReason::TerminalUsageNotObserved => {
            UsageIssueReason::TerminalNotObserved
        }
    }
}

pub fn field_quantity_key(
    field: WireField,
) -> Option<cyder_domain::usage::observation::UsageQuantityKey> {
    use cyder_domain::usage::observation::{
        IMAGE_OUTPUT_FINAL, UsageCache, UsageDirection, UsageMeasure, UsageModality,
        UsageObservationScope, UsagePurpose, UsageQuantityKey,
    };
    let key = |measure, direction, modality, cache, purpose| UsageQuantityKey {
        measure,
        direction,
        modality,
        cache,
        purpose,
        scope: UsageObservationScope::Component,
    };
    Some(match field {
        WireField::Meter(WireMeter::TokenUncachedInput) => key(
            UsageMeasure::Token,
            UsageDirection::Input,
            UsageModality::Text,
            UsageCache::Uncached,
            UsagePurpose::Standard,
        ),
        WireField::Meter(WireMeter::TokenCacheWrite) => key(
            UsageMeasure::Token,
            UsageDirection::Input,
            UsageModality::Text,
            UsageCache::Write,
            UsagePurpose::Standard,
        ),
        WireField::Meter(WireMeter::TokenCacheRead) => key(
            UsageMeasure::Token,
            UsageDirection::Input,
            UsageModality::Text,
            UsageCache::Read,
            UsagePurpose::Standard,
        ),
        WireField::Meter(WireMeter::TokenOutput) => key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Text,
            UsageCache::NotApplicable,
            UsagePurpose::Standard,
        ),
        WireField::Meter(WireMeter::RequestCount) => return None,
        WireField::Meter(WireMeter::ImageInputCount) => key(
            UsageMeasure::Image,
            UsageDirection::Input,
            UsageModality::Image,
            UsageCache::NotApplicable,
            UsagePurpose::ReferenceImage,
        ),
        WireField::Meter(WireMeter::ImageOutputCount) => IMAGE_OUTPUT_FINAL,
        WireField::Detail(WireDetail::ReasoningOutputTokens) => key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Text,
            UsageCache::NotApplicable,
            UsagePurpose::Reasoning,
        ),
        WireField::Detail(WireDetail::ImageInputTokens) => key(
            UsageMeasure::Token,
            UsageDirection::Input,
            UsageModality::Image,
            UsageCache::Uncached,
            UsagePurpose::Standard,
        ),
        WireField::Detail(WireDetail::ImageOutputTokens) => key(
            UsageMeasure::Token,
            UsageDirection::Output,
            UsageModality::Image,
            UsageCache::NotApplicable,
            UsagePurpose::Standard,
        ),
    })
}
