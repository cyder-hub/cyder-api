use super::{EvidenceEnvelopeV16Input, EvidenceEnvelopeValidationError as Error};
use crate::{
    cost::{
        UsdCostCoverage,
        rating::{
            CostFactDraft, RatingContextSnapshot, RatingEngineInput, RatingRequestOutcome,
            RatingStatus, encode_cost_fact_detail, rate_cost_fact, rate_model_free_cost_fact,
        },
    },
    credit::TerminalCreditSettlementDraft,
    enums::{BillingMode, RequestRecordStatus, UpstreamOutcome},
    request_evidence::*,
    request_patch::RequestPatchExplainStatus,
    usage::{UsageBillability, UsageFact, UsageProducerProfile},
};

pub(super) fn validate_generation_selection(record: &RequestRecord) -> Result<(), Error> {
    let Some(api) = record
        .target()
        .and_then(|target| target.channel_api.as_ref())
    else {
        return Ok(());
    };
    let identity = api.identity();
    if identity.rules_version() != crate::channel::CHANNEL_RULES_VERSION {
        return Err(Error::GenerationSelectionInvalid);
    }
    api.generation_api_policy()
        .ok_or(Error::GenerationSelectionInvalid)?
        .validate_target(identity)
        .map_err(|_| Error::GenerationSelectionInvalid)?;
    if record.operation() == crate::enums::RequestOperation::Generation {
        let proof = api
            .generation_selection()
            .ok_or(Error::GenerationSelectionInvalid)?;
        let reason = api
            .selection_reason()
            .try_into()
            .map_err(|_| Error::GenerationSelectionInvalid)?;
        proof
            .validate_target(identity, record.downstream_protocol(), reason)
            .map_err(|_| Error::GenerationSelectionInvalid)?;
        if Some(proof.policy()) != api.generation_api_policy() {
            return Err(Error::GenerationSelectionInvalid);
        }
    } else if api.generation_selection().is_some()
        || api.selection_reason() != ChannelApiSelectionReason::OnlyLegalApi
    {
        return Err(Error::GenerationSelectionInvalid);
    }
    Ok(())
}

pub(super) fn validate_financial_parts(input: &EvidenceEnvelopeV16Input) -> Result<(), Error> {
    let record = &input.request_record;
    if (record.upstream_outcome() == UpstreamOutcome::NotDispatched) != input.usage_fact.is_none() {
        return Err(Error::UsageFactInvalid);
    }
    let Some(usage) = &input.usage_fact else {
        if input.billing_context.is_some()
            || input.rating_context.is_some()
            || input.initial_cost_fact.is_some()
            || input.terminal_credit.is_some()
            || input.usd_initial_capture.is_some()
        {
            return Err(Error::InitialCostFactInvalid);
        }
        return Ok(());
    };
    let api = record
        .target()
        .and_then(|target| target.channel_api.as_ref())
        .ok_or(Error::UsageFactInvalid)?;
    let profile = UsageProducerProfile::for_channel_api(&api.identity().api())
        .map_err(|_| Error::UsageFactInvalid)?;
    usage
        .validate_for_profile(profile)
        .map_err(|_| Error::UsageFactInvalid)?;
    if let Some(billing) = &input.billing_context {
        billing
            .validate_for_record(record)
            .map_err(|_| Error::BillingContextInvalid)?;
        if billing.rating_context() != input.rating_context.as_ref() {
            return Err(Error::BillingContextInvalid);
        }
    }
    match (usage.billability(), input.rating_context.as_ref()) {
        (UsageBillability::Billable, Some(context)) => {
            if context.channel_api() != api.identity()
                || record.timing().upstream_request_sent_at != Some(context.pricing_at())
            {
                return Err(Error::RatingContextInvalid);
            }
        }
        (UsageBillability::Billable, None)
            if input
                .billing_context
                .as_ref()
                .is_some_and(|billing| billing.billing_mode() == BillingMode::Free) => {}
        (UsageBillability::NotBillable, None) if input.billing_context.is_none() => {}
        _ => return Err(Error::RatingContextInvalid),
    }
    let expected = build_initial_cost_fact(
        record,
        Some(usage),
        input.billing_context.as_ref(),
        input.rating_context.as_ref(),
    )?;
    if input.initial_cost_fact != expected {
        return Err(Error::InitialCostFactInvalid);
    }
    if input.terminal_credit
        != build_terminal_credit_settlement(
            input.billing_context.as_ref(),
            input.initial_cost_fact.as_ref(),
        )?
    {
        return Err(Error::CreditSettlementInvalid);
    }
    validate_usd_capture(input)
}

pub fn build_initial_cost_fact(
    record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
    billing_context: Option<&BillingContextSnapshot>,
    rating_context: Option<&RatingContextSnapshot>,
) -> Result<Option<CostFactDraft>, Error> {
    usage_fact
        .map(|usage| {
            match billing_context.map(BillingContextSnapshot::billing_mode) {
                Some(BillingMode::Free) => {
                    rate_model_free_cost_fact(usage, rating_request_outcome(record))
                }
                Some(BillingMode::Metered) | None => rate_cost_fact(RatingEngineInput {
                    request_outcome: rating_request_outcome(record),
                    usage,
                    context: rating_context,
                }),
            }
            .map_err(|_| Error::InitialCostFactInvalid)
        })
        .transpose()
}

pub fn build_terminal_credit_settlement(
    billing_context: Option<&BillingContextSnapshot>,
    initial_cost_fact: Option<&CostFactDraft>,
) -> Result<Option<TerminalCreditSettlementDraft>, Error> {
    let (Some(billing), Some(fact)) = (billing_context, initial_cost_fact) else {
        return Ok(None);
    };
    if billing.billing_mode() == BillingMode::Free || fact.status() == RatingStatus::NotBillable {
        return Ok(None);
    }
    let fx = billing.fx().ok_or(Error::CreditSettlementInvalid)?;
    let credit = billing.credit().ok_or(Error::CreditSettlementInvalid)?;
    let money = match fact.status() {
        RatingStatus::Rated => fact.calculated(),
        RatingStatus::PartiallyRated => fact.known_subtotal(),
        RatingStatus::Unrated | RatingStatus::RatingFailed => None,
        RatingStatus::NotBillable => unreachable!("not-billable facts returned above"),
    };
    if money.is_some_and(|money| money.currency != fx.source_currency) {
        return Err(Error::CreditSettlementInvalid);
    }
    TerminalCreditSettlementDraft::from_metered_cost(
        credit.facts.api_key_id,
        credit.facts.account_id,
        fx.fact_id,
        credit.facts.currency,
        fx.ratio,
        fact.status(),
        money.map(|money| money.amount_picos),
    )
    .map(Some)
    .map_err(|_| Error::CreditSettlementInvalid)
}

pub fn rating_request_outcome(record: &RequestRecord) -> RatingRequestOutcome {
    match record.outcome().status {
        RequestRecordStatus::Success => RatingRequestOutcome::Succeeded,
        RequestRecordStatus::Cancelled => RatingRequestOutcome::Cancelled,
        RequestRecordStatus::Error
            if record.upstream_outcome() == UpstreamOutcome::Indeterminate =>
        {
            RatingRequestOutcome::Indeterminate
        }
        RequestRecordStatus::Error => RatingRequestOutcome::Failed,
    }
}

fn validate_usd_capture(input: &EvidenceEnvelopeV16Input) -> Result<(), Error> {
    let Some(capture) = &input.usd_initial_capture else {
        return Ok(());
    };
    let fact = input
        .initial_cost_fact
        .as_ref()
        .ok_or(Error::UsdInitialCaptureInvalid)?;
    // Public historical/common USD DTOs have Deserialize; revalidate their native invariants.
    crate::cost::UsdInitialCapture::try_new(capture.source().clone(), capture.valuation().clone())
        .map_err(|_| Error::UsdInitialCaptureInvalid)?;
    let money = fact.calculated().or_else(|| fact.known_subtotal());
    let currency = money.map(|money| &money.currency).or_else(|| {
        fact.context()
            .and_then(|context| context.version())
            .map(|version| version.currency())
    });
    let coverage = match fact.status() {
        RatingStatus::Rated => UsdCostCoverage::Complete,
        RatingStatus::PartiallyRated => UsdCostCoverage::Partial,
        RatingStatus::RatingFailed if money.is_some() => UsdCostCoverage::Partial,
        _ => UsdCostCoverage::Unknown,
    };
    let source = capture.source();
    let detail = encode_cost_fact_detail(fact).map_err(|_| Error::UsdInitialCaptureInvalid)?;
    if source.rating_fingerprint() != fact.input_fingerprint()
        || source.detail_sha256() != *detail.digest().as_bytes()
        || source.coverage() != coverage
        || source.currency() != currency
        || source.amount_picos() != money.map(|money| money.amount_picos)
        || input.request_record.timing().upstream_request_sent_at != Some(source.pricing_at())
    {
        return Err(Error::UsdInitialCaptureInvalid);
    }
    Ok(())
}

pub(super) fn validate_diagnostic_identity(
    record: &RequestRecord,
    timeline: &DiagnosticTimelineV3,
) -> Result<(), Error> {
    let api = record
        .target()
        .and_then(|target| target.channel_api.as_ref());
    let patch = api.and_then(SelectedChannelApiSnapshot::request_patch);
    let invalid_patch_failure = timeline.events().iter().find_map(|event| {
        let DiagnosticDetailV5::ChannelApiPlanningFailed(detail) = event.detail() else {
            return None;
        };
        (detail.failure == ChannelApiPlanningFailureV2::InvalidPatch
            || detail
                .generation_planning_failure
                .as_ref()
                .is_some_and(|proof| {
                    proof.candidates().iter().any(|candidate| {
                        matches!(
                            candidate.disposition,
                            GenerationCandidateDisposition::Excluded {
                                reason: GenerationCandidateExclusion::PatchContractMismatch
                            }
                        )
                    })
                }))
        .then_some(detail)
    });
    let invalid_patch_evaluation = timeline.events().iter().find_map(|event| {
        let DiagnosticDetailV5::PatchEvaluated(detail) = event.detail() else {
            return None;
        };
        (!detail.executable).then_some(detail)
    });
    let invalid_patch_context = patch.is_none()
        && record.upstream_outcome() == UpstreamOutcome::NotDispatched
        && record.outcome().status != RequestRecordStatus::Success
        && record.target().is_some_and(|target| {
            invalid_patch_failure.is_some_and(|failure| {
                failure.provider_id == target.provider.id
                    && failure.channel_type.definition().apis.iter().any(|api| {
                        invalid_patch_evaluation.is_some_and(|evaluation| {
                            api.request_contract == evaluation.request_contract
                                && failure.generation_planning_failure.as_ref().is_none_or(|proof|
                                    proof.candidates().iter().any(|candidate| candidate.api_id == api.id
                                        && matches!(candidate.disposition, GenerationCandidateDisposition::Excluded {
                                            reason: GenerationCandidateExclusion::PatchContractMismatch
                                        }))
                                )
                        })
                    })
            }) && invalid_patch_evaluation.is_some_and(|evaluation| {
                evaluation.provider_id == target.provider.id
                    && evaluation.model_id == Some(target.model.id)
                    && evaluation.relevant_layer_count > 0
                    && evaluation.suffix.as_ref().map(DiagnosticTextV1::value)
                        == record.facts().resolved_patch_suffix.as_deref()
            })
        });
    for event in timeline.events() {
        if event.occurred_after_ms() > record.timing().total_duration_ms {
            return Err(Error::DiagnosticIdentityInvalid);
        }
        match event.detail() {
            DiagnosticDetailV5::ChannelApiSelected(detail) => {
                if api.is_none_or(|api| {
                    api.identity() != detail.identity
                        || api.selection_reason() != detail.reason
                        || api.generation_selection() != detail.generation_selection.as_ref()
                }) || detail.downstream_protocol != record.downstream_protocol()
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::ChannelApiPlanningFailed(detail) => {
                if let Some(proof) = &detail.generation_planning_failure {
                    let target = record.target().ok_or(Error::DiagnosticIdentityInvalid)?;
                    proof
                        .validate_target(
                            target.provider.id,
                            target.provider.version_id,
                            target.model.id,
                            target.model.version_id,
                            record.downstream_protocol(),
                        )
                        .map_err(|_| Error::DiagnosticIdentityInvalid)?;
                }
                if record.upstream_outcome() != UpstreamOutcome::NotDispatched
                    || record.outcome().status == RequestRecordStatus::Success
                    || detail.downstream_protocol != record.downstream_protocol()
                    || detail.operation != record.operation()
                    || record
                        .target()
                        .is_some_and(|target| target.provider.id != detail.provider_id)
                    || api
                        .is_some_and(|api| api.identity().api().channel_type != detail.channel_type)
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::ProviderKeySelected(detail) => {
                if api
                    .and_then(SelectedChannelApiSnapshot::provider_credential)
                    .is_none_or(|credential| credential.id() != detail.provider_key_id)
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::ProviderKeySelectionFailed(_) => {
                if record.upstream_outcome() != UpstreamOutcome::NotDispatched
                    || record.outcome().status == RequestRecordStatus::Success
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::PatchEvaluated(detail) => {
                let Some(patch) = patch else {
                    if !invalid_patch_context || Some(detail) != invalid_patch_evaluation {
                        return Err(Error::DiagnosticIdentityInvalid);
                    }
                    continue;
                };
                let relevant_layer_count = [
                    patch.provider_base(),
                    patch.model_base(),
                    patch.provider_suffix(),
                    patch.model_suffix(),
                ]
                .into_iter()
                .flatten()
                .count();
                if detail.provider_id != patch.provider_id()
                    || detail.model_id != Some(patch.model_id())
                    || detail.request_contract != patch.request_contract()
                    || detail.executable != patch.executable()
                    || usize::try_from(detail.relevant_layer_count).ok()
                        != Some(relevant_layer_count)
                    || (detail.conflict_count > 0) != patch.has_conflicts()
                    || detail.suffix.as_ref().map(DiagnosticTextV1::value) != patch.suffix()
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::PatchLayer(detail) => {
                if patch.is_none() && invalid_patch_context {
                    continue;
                }
                let frozen =
                    patch_variant(patch, detail.origin, detail.variant_id, detail.version_id)?;
                let status = match frozen.status() {
                    RequestPatchExplainStatus::Effective => PatchLayerStatusV1::Effective,
                    RequestPatchExplainStatus::Overridden => PatchLayerStatusV1::Overridden,
                    RequestPatchExplainStatus::Conflicted => PatchLayerStatusV1::Conflicted,
                    RequestPatchExplainStatus::Masked => PatchLayerStatusV1::Masked,
                    RequestPatchExplainStatus::Dormant => PatchLayerStatusV1::Dormant,
                };
                if frozen.enabled() != detail.enabled
                    || frozen.applicability() != detail.applicability
                    || status != detail.status
                {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::PatchRuleApplied(detail) => {
                if patch.is_none() && invalid_patch_context {
                    continue;
                }
                patch_variant(patch, detail.origin, detail.variant_id, detail.version_id)?;
            }
            DiagnosticDetailV5::PatchRuleOverridden(detail) => {
                if patch.is_none() && invalid_patch_context {
                    continue;
                }
                patch_variant(patch, detail.origin, detail.variant_id, detail.version_id)?;
                let patch = patch.ok_or(Error::DiagnosticIdentityInvalid)?;
                if ![
                    patch.provider_base(),
                    patch.model_base(),
                    patch.provider_suffix(),
                    patch.model_suffix(),
                ]
                .into_iter()
                .flatten()
                .any(|variant| {
                    variant.variant_id() == detail.effective_variant_id
                        && variant.version_id() == detail.effective_version_id
                }) {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
            }
            DiagnosticDetailV5::PatchConflict(detail) => {
                if patch.is_none()
                    && invalid_patch_context
                    && invalid_patch_evaluation
                        .is_some_and(|evaluation| evaluation.conflict_count > 0)
                {
                    continue;
                }
                if !patch.is_some_and(FrozenRequestPatchSnapshot::has_conflicts) {
                    return Err(Error::DiagnosticIdentityInvalid);
                }
                patch_variant(
                    patch,
                    detail.lower_origin,
                    detail.lower_variant_id,
                    detail.lower_version_id,
                )?;
                patch_variant(
                    patch,
                    detail.higher_origin,
                    detail.higher_variant_id,
                    detail.higher_version_id,
                )?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn patch_variant(
    patch: Option<&FrozenRequestPatchSnapshot>,
    origin: PatchVariantOriginV2,
    variant_id: i64,
    version_id: i64,
) -> Result<&FrozenRequestPatchVariantSnapshot, Error> {
    let patch = patch.ok_or(Error::DiagnosticIdentityInvalid)?;
    let variant = match origin {
        PatchVariantOriginV2::ProviderBase => patch.provider_base(),
        PatchVariantOriginV2::ModelBase => patch.model_base(),
        PatchVariantOriginV2::ProviderSuffix => patch.provider_suffix(),
        PatchVariantOriginV2::ModelSuffix => patch.model_suffix(),
    }
    .ok_or(Error::DiagnosticIdentityInvalid)?;
    if variant.variant_id() != variant_id || variant.version_id() != version_id {
        return Err(Error::DiagnosticIdentityInvalid);
    }
    Ok(variant)
}

pub(super) fn validate_artifacts(
    request_id: &RequestRecordId,
    manifests: &[ArtifactInitialManifestV4],
) -> Result<(), Error> {
    if manifests.len() > 4 {
        return Err(Error::ArtifactInitialManifestInvalid);
    }
    let mut previous = None;
    for manifest in manifests {
        manifest
            .validate()
            .map_err(|_| Error::ArtifactInitialManifestInvalid)?;
        if manifest.request_id() != request_id
            || previous.is_some_and(|kind: u8| kind >= manifest.artifact_kind().canonical_order())
        {
            return Err(Error::ArtifactInitialManifestInvalid);
        }
        previous = Some(manifest.artifact_kind().canonical_order());
    }
    Ok(())
}
