use std::collections::BTreeSet;

use crate::{
    enums::ExecutionStage,
    {request_evidence::RequestRecordId, usage::UsageIssueReason},
};

#[cfg(any(test, feature = "test-support"))]
use crate::{
    enums::{DownstreamProtocol, RequestPatchOperation, RequestPatchPlacement},
    {
        request_evidence::{
            TransformAction, TransformOutcomeKind, TransformPhase, TransformReasonCode,
            TransformSemanticUnit,
        },
        usage::UsageFieldSet,
    },
};

use super::{
    contract::{
        DiagnosticScopeV4, DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V4,
        MAX_PATCH_DETAIL_EVENTS_V4, MAX_PATCH_LAYER_EVENTS_V4, MAX_RECORDED_DECISION_EVENTS_V4,
        MAX_TRANSFORM_EVENTS_PER_SEGMENT_V4, MAX_TRANSFORM_EVENTS_V4, invalid,
    },
    detail::{
        CollectionTruncatedDetailV1, DiagnosticDetailV4, PatchConflictDetailV2,
        PatchRuleAppliedDetailV2, PatchRuleOverriddenDetailV2, TransformSegmentV3,
    },
    event::DiagnosticEventV4,
};

#[cfg(any(test, feature = "test-support"))]
use super::{
    contract::{DiagnosticTextV1, MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V4},
    detail::{
        AclDecisionDetailV1, AclEffectV1, ChannelApiSelectedDetailV2, PatchEvaluatedDetailV2,
        PatchLayerDetailV2, PatchLayerStatusV1, PatchTargetRelationV1, PatchVariantOriginV2,
        ProviderKeySelectedDetailV1, ProviderKeySelectionStrategyV1, TransformIssueDetailV3,
        TransformSegmentSummaryDetailV3, UsageObservationDegradedDetailV1,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchOmissionCategory {
    Applied,
    Overridden,
    Conflict,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OmissionAccumulatorV4 {
    first_stage: Option<ExecutionStage>,
    first_occurred_after_ms: Option<i64>,
    omitted: u64,
    omitted_applied: u64,
    omitted_overridden: u64,
    omitted_conflict: u64,
}

impl OmissionAccumulatorV4 {
    fn omit(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        category: Option<PatchOmissionCategory>,
    ) {
        self.first_stage.get_or_insert(stage);
        self.first_occurred_after_ms
            .get_or_insert(occurred_after_ms);
        self.omitted = self.omitted.saturating_add(1);
        match category {
            Some(PatchOmissionCategory::Applied) => {
                self.omitted_applied = self.omitted_applied.saturating_add(1);
            }
            Some(PatchOmissionCategory::Overridden) => {
                self.omitted_overridden = self.omitted_overridden.saturating_add(1);
            }
            Some(PatchOmissionCategory::Conflict) => {
                self.omitted_conflict = self.omitted_conflict.saturating_add(1);
            }
            None => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticCollectorV4 {
    request_id: RequestRecordId,
    events: Vec<DiagnosticEventV4>,
    observed: u64,
    seen_channel: bool,
    seen_acl: bool,
    seen_governance: bool,
    seen_provider_key: bool,
    seen_billing: bool,
    seen_patch_evaluation: bool,
    patch_layer_events: usize,
    seen_patch_layer_origins: BTreeSet<&'static str>,
    patch_detail_events: usize,
    transform_events: usize,
    seen_transform_segments: BTreeSet<TransformSegmentV3>,
    seen_usage_reasons: BTreeSet<UsageIssueReason>,
    omissions: OmissionAccumulatorV4,
}

impl DiagnosticCollectorV4 {
    pub fn new(request_id: RequestRecordId) -> Self {
        Self {
            request_id,
            events: Vec::with_capacity(MAX_DIAGNOSTIC_EVENTS_V4),
            observed: 0,
            seen_channel: false,
            seen_acl: false,
            seen_governance: false,
            seen_provider_key: false,
            seen_billing: false,
            seen_patch_evaluation: false,
            patch_layer_events: 0,
            seen_patch_layer_origins: BTreeSet::new(),
            patch_detail_events: 0,
            transform_events: 0,
            seen_transform_segments: BTreeSet::new(),
            seen_usage_reasons: BTreeSet::new(),
            omissions: OmissionAccumulatorV4::default(),
        }
    }

    pub fn try_record(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV4,
    ) -> Result<bool, DiagnosticValidationError> {
        if matches!(
            detail,
            DiagnosticDetailV4::CollectionTruncated(_)
                | DiagnosticDetailV4::TransformSegmentSummarized(_)
                | DiagnosticDetailV4::TransformIssueGrouped(_)
        ) {
            return Err(invalid(
                "event.detail",
                "Transform batches and COLLECTION_TRUNCATED are collector-owned",
            ));
        }
        if occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }

        validate_collection_input(&self.request_id, occurred_after_ms)?;
        detail.validate()?;
        let within_domain_budget = self.reserve_domain_slot(&detail)?;
        self.observed = self.observed.saturating_add(1);
        let category = patch_omission_category(&detail);
        if !within_domain_budget || self.events.len() >= MAX_RECORDED_DECISION_EVENTS_V4 {
            self.omissions.omit(stage, occurred_after_ms, category);
            return Ok(false);
        }

        let event = DiagnosticEventV4::try_new(
            self.request_id.clone(),
            self.events.len() + 1,
            stage,
            occurred_after_ms,
            detail,
        )?;
        self.events.push(event);
        Ok(true)
    }

    pub fn record_transform_segment(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        segment: TransformSegmentV3,
        details: Vec<DiagnosticDetailV4>,
    ) -> Result<bool, DiagnosticValidationError> {
        validate_collection_input(&self.request_id, occurred_after_ms)?;
        validate_transform_batch(segment, &details)?;
        if self.seen_transform_segments.contains(&segment) {
            return Ok(false);
        }
        if segment.is_response()
            && self
                .seen_transform_segments
                .iter()
                .copied()
                .any(TransformSegmentV3::is_response)
        {
            return Err(invalid(
                "transform.segment",
                "NON_STREAM_RESPONSE and STREAM_RESPONSE are mutually exclusive",
            ));
        }
        if self.transform_events.saturating_add(details.len()) > MAX_TRANSFORM_EVENTS_V4 {
            return Err(invalid(
                "transform.event_count",
                "exceeds the Transform domain budget",
            ));
        }
        if self.events.len().saturating_add(details.len()) > MAX_RECORDED_DECISION_EVENTS_V4 {
            return Err(invalid(
                "event.count",
                "fixed domain budgets exceed the sealed event limit",
            ));
        }

        let mut projected = Vec::with_capacity(details.len());
        for detail in details {
            projected.push(DiagnosticEventV4::try_new(
                self.request_id.clone(),
                self.events.len() + projected.len() + 1,
                stage,
                occurred_after_ms,
                detail,
            )?);
        }
        self.observed = self.observed.saturating_add(projected.len() as u64);
        self.transform_events += projected.len();
        self.seen_transform_segments.insert(segment);
        self.events.extend(projected);
        Ok(true)
    }

    pub fn record_patch_details<C, A, O>(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        conflicts: C,
        applied: A,
        overridden: O,
    ) -> Result<(), DiagnosticValidationError>
    where
        C: IntoIterator<Item = PatchConflictDetailV2>,
        A: IntoIterator<Item = PatchRuleAppliedDetailV2>,
        O: IntoIterator<Item = PatchRuleOverriddenDetailV2>,
    {
        for detail in conflicts {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV4::PatchConflict(detail),
            )?;
        }
        for detail in applied {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV4::PatchRuleApplied(detail),
            )?;
        }
        for detail in overridden {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetailV4::PatchRuleOverridden(detail),
            )?;
        }
        Ok(())
    }

    pub fn into_events(mut self) -> Vec<DiagnosticEventV4> {
        if self.omissions.omitted == 0 {
            return self.events;
        }

        let detail = CollectionTruncatedDetailV1 {
            limit: MAX_DIAGNOSTIC_EVENTS_V4 as u32,
            observed: self.observed,
            recorded: self.events.len() as u32,
            omitted: self.omissions.omitted,
            omitted_applied: self.omissions.omitted_applied,
            omitted_overridden: self.omissions.omitted_overridden,
            omitted_conflict: self.omissions.omitted_conflict,
        };
        let event = DiagnosticEventV4::try_new(
            self.request_id,
            self.events.len() + 1,
            self.omissions
                .first_stage
                .unwrap_or(ExecutionStage::Receive),
            self.omissions.first_occurred_after_ms.unwrap_or_default(),
            DiagnosticDetailV4::CollectionTruncated(detail),
        )
        .expect("collector-owned truncation detail must satisfy the V4 contract");
        self.events.push(event);
        self.events
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_event_sequence_for_test(&mut self, index: usize, sequence: u16) {
        self.events[index].set_sequence_for_test(sequence);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn full_contract_for_test(request_id: RequestRecordId, target: &str) -> Self {
        let mut collector = Self::new(request_id);
        collector
            .try_record(
                ExecutionStage::Authentication,
                1,
                DiagnosticDetailV4::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
            )
            .expect("ACL fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Capability,
                2,
                DiagnosticDetailV4::ChannelApiSelected(ChannelApiSelectedDetailV2 {
                    identity: channel_identity_for_test(),
                    downstream_protocol: DownstreamProtocol::Openai,
                    reason: crate::request_evidence::ChannelApiSelectionReason::ChannelDefault,
                    total_count: 3,
                    eligible_count: 1,
                    protocol_match_count: 0,
                }),
            )
            .expect("channel fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Patch,
                3,
                DiagnosticDetailV4::PatchEvaluated(PatchEvaluatedDetailV2 {
                    provider_id: 1,
                    request_contract: crate::channel::ApiRequestContractId::Responses,
                    applicability: crate::request_patch::RequestPatchApplicability::Applicable,
                    model_id: Some(2),
                    suffix: Some(DiagnosticTextV1::new(target)),
                    executable: false,
                    relevant_layer_count: MAX_PATCH_LAYER_EVENTS_V4 as u32,
                    applied_count: (MAX_PATCH_DETAIL_EVENTS_V4 - 2) as u32,
                    overridden_count: 2,
                    conflict_count: 1,
                    failure: Some(super::detail::PatchEvaluationFailureKindV2::Conflict),
                }),
            )
            .expect("Patch evaluation fixture should be valid");
        for variant_id in 1..=MAX_PATCH_LAYER_EVENTS_V4 as i64 {
            collector
                .try_record(
                    ExecutionStage::Patch,
                    3,
                    DiagnosticDetailV4::PatchLayer(PatchLayerDetailV2 {
                        applicability: crate::request_patch::RequestPatchApplicability::Applicable,
                        variant_id,
                        version_id: variant_id + 1_000,
                        origin: [
                            PatchVariantOriginV2::ProviderBase,
                            PatchVariantOriginV2::ModelBase,
                            PatchVariantOriginV2::ProviderSuffix,
                            PatchVariantOriginV2::ModelSuffix,
                        ][variant_id as usize - 1],
                        status: PatchLayerStatusV1::Effective,
                        rule_count: 1,
                        enabled: true,
                        tombstone: false,
                    }),
                )
                .expect("Patch layer fixture should be valid");
        }
        collector
            .record_patch_details(
                ExecutionStage::Patch,
                3,
                [PatchConflictDetailV2 {
                    lower_variant_id: 1,
                    lower_version_id: 101,
                    lower_rule_ordinal: 1,
                    lower_origin: PatchVariantOriginV2::ProviderBase,
                    higher_variant_id: 2,
                    higher_version_id: 102,
                    higher_rule_ordinal: 1,
                    higher_origin: PatchVariantOriginV2::ModelBase,
                    placement: RequestPatchPlacement::Body,
                    lower_target: DiagnosticTextV1::new(target),
                    higher_target: DiagnosticTextV1::new(target),
                    target_relation: PatchTargetRelationV1::Equal,
                }],
                (0..MAX_PATCH_DETAIL_EVENTS_V4 - 2).map(|index| PatchRuleAppliedDetailV2 {
                    variant_id: 1,
                    version_id: 101,
                    rule_ordinal: index as u16 + 1,
                    origin: PatchVariantOriginV2::ProviderBase,
                    placement: RequestPatchPlacement::Body,
                    target: DiagnosticTextV1::new(target),
                    action: RequestPatchOperation::Set,
                    application_order: index as u32 + 1,
                }),
                (0..2).map(|index| PatchRuleOverriddenDetailV2 {
                    variant_id: 2,
                    version_id: 102,
                    rule_ordinal: index as u16 + 1,
                    origin: PatchVariantOriginV2::ModelBase,
                    placement: RequestPatchPlacement::Body,
                    target: DiagnosticTextV1::new(target),
                    action: RequestPatchOperation::Set,
                    effective_variant_id: 1,
                    effective_version_id: 101,
                    effective_rule_ordinal: 1,
                }),
            )
            .expect("Patch detail fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Governance,
                4,
                DiagnosticDetailV4::GovernanceAdmitted,
            )
            .expect("governance fixture should be valid");
        collector
            .try_record(
                ExecutionStage::Materialize,
                5,
                DiagnosticDetailV4::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 1,
                }),
            )
            .expect("Provider Key fixture should be valid");
        for (reason, field) in UsageIssueReason::ALL
            .into_iter()
            .zip(crate::usage::UsageField::ALL)
        {
            collector
                .try_record(
                    ExecutionStage::UpstreamResponse,
                    5,
                    DiagnosticDetailV4::UsageObservationDegraded(
                        UsageObservationDegradedDetailV1 {
                            reason,
                            affected_fields: UsageFieldSet::from_field(field),
                        },
                    ),
                )
                .expect("Usage diagnostic fixture should be valid");
        }
        for (segment, stage) in [
            (TransformSegmentV3::Request, ExecutionStage::Transform),
            (
                TransformSegmentV3::NonStreamResponse,
                ExecutionStage::UpstreamResponse,
            ),
        ] {
            collector
                .record_transform_segment(stage, 6, segment, full_transform_batch_for_test(segment))
                .expect("full Transform fixture should be valid");
        }
        collector
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn full_non_patch_contract_for_test(request_id: RequestRecordId, target: &str) -> Self {
        let mut collector = Self::full_contract_for_test(request_id, target);
        collector
            .events
            .retain(|event| event.scope() != DiagnosticScopeV4::RequestPatch);
        for (index, event) in collector.events.iter_mut().enumerate() {
            event.set_sequence_for_test(u16::try_from(index + 1).expect("event budget fits u16"));
        }
        collector.observed = u64::try_from(collector.events.len())
            .expect("event budget fits u64")
            .saturating_add(collector.omissions.omitted);
        collector.seen_patch_evaluation = false;
        collector.patch_layer_events = 0;
        collector.seen_patch_layer_origins.clear();
        collector.patch_detail_events = 0;
        collector
    }

    /// The same bounded union fixture, with decisions owned by a real current
    /// immutable record. Local directories have no invented API or credential.
    #[cfg(any(test, feature = "test-support"))]
    pub fn full_non_patch_contract_for_record_for_test(
        record: &crate::request_evidence::RequestRecord,
        target: &str,
    ) -> Self {
        let mut collector =
            Self::full_non_patch_contract_for_test(record.request_id().clone(), target);
        let api = record
            .target()
            .and_then(|target| target.channel_api.as_ref());
        collector.events = collector
            .events
            .into_iter()
            .filter_map(|event| {
                let detail = match event.detail() {
                    DiagnosticDetailV4::ChannelApiSelected(detail) => {
                        let api = api?;
                        DiagnosticDetailV4::ChannelApiSelected(ChannelApiSelectedDetailV2 {
                            identity: api.identity(),
                            downstream_protocol: record.downstream_protocol(),
                            reason: api.selection_reason(),
                            total_count: detail.total_count,
                            eligible_count: detail.eligible_count,
                            protocol_match_count: if api.selection_reason()
                                == crate::request_evidence::ChannelApiSelectionReason::ProtocolMatch
                            {
                                1
                            } else {
                                0
                            },
                        })
                    }
                    DiagnosticDetailV4::ProviderKeySelected(detail) => {
                        let credential = api?.provider_credential()?;
                        DiagnosticDetailV4::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                            provider_key_id: credential.id(),
                            strategy: detail.strategy,
                            eligible_count: detail.eligible_count,
                        })
                    }
                    detail => detail.clone(),
                };
                Some((event.stage(), event.occurred_after_ms(), detail))
            })
            .enumerate()
            .map(|(index, (stage, offset, detail))| {
                DiagnosticEventV4::try_new(
                    record.request_id().clone(),
                    index + 1,
                    stage,
                    offset,
                    detail,
                )
                .expect("current-record diagnostic fixture remains valid")
            })
            .collect();
        collector.observed = u64::try_from(collector.events.len())
            .expect("event budget fits u64")
            .saturating_add(collector.omissions.omitted);
        collector
    }

    fn reserve_domain_slot(
        &mut self,
        detail: &DiagnosticDetailV4,
    ) -> Result<bool, DiagnosticValidationError> {
        let duplicate = match detail.scope() {
            DiagnosticScopeV4::ChannelApi => replace_true(&mut self.seen_channel),
            DiagnosticScopeV4::ApiKeyAcl => replace_true(&mut self.seen_acl),
            DiagnosticScopeV4::ApiKeyGovernance => replace_true(&mut self.seen_governance),
            DiagnosticScopeV4::ProviderKey => replace_true(&mut self.seen_provider_key),
            DiagnosticScopeV4::RequestPatch => false,
            DiagnosticScopeV4::Transform => {
                return Err(invalid(
                    "transform.batch",
                    "Transform events must use record_transform_segment",
                ));
            }
            DiagnosticScopeV4::Usage => {
                let DiagnosticDetailV4::UsageObservationDegraded(detail) = detail else {
                    return Err(invalid("usage.detail", "must use the typed Usage detail"));
                };
                if !self.seen_usage_reasons.insert(detail.reason) {
                    return Err(invalid(
                        "usage.reason",
                        "only one aggregated event is allowed per reason",
                    ));
                }
                false
            }
            DiagnosticScopeV4::Billing => replace_true(&mut self.seen_billing),
            DiagnosticScopeV4::Evidence => unreachable!("manual truncation is rejected first"),
        };
        if duplicate {
            return Err(invalid(
                "event.scope",
                "only one non-Patch decision is allowed per scope",
            ));
        }

        match detail {
            DiagnosticDetailV4::PatchEvaluated(_) => {
                if replace_true(&mut self.seen_patch_evaluation) {
                    return Err(invalid(
                        "patch.evaluation",
                        "only one evaluation event is allowed",
                    ));
                }
            }
            DiagnosticDetailV4::PatchLayer(detail) => {
                if self.patch_layer_events >= MAX_PATCH_LAYER_EVENTS_V4 {
                    return Ok(false);
                }
                if !self.seen_patch_layer_origins.insert(detail.origin.as_str()) {
                    return Err(invalid(
                        "patch.layer",
                        "only one event is allowed per frozen layer",
                    ));
                }
                self.patch_layer_events += 1;
            }
            DiagnosticDetailV4::PatchRuleApplied(_)
            | DiagnosticDetailV4::PatchRuleOverridden(_)
            | DiagnosticDetailV4::PatchConflict(_) => {
                if self.patch_detail_events >= MAX_PATCH_DETAIL_EVENTS_V4 {
                    return Ok(false);
                }
                self.patch_detail_events += 1;
            }
            _ => {}
        }
        Ok(true)
    }
}

#[cfg(test)]
mod current_record_fixture_tests {
    use super::*;
    use crate::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelCredentialForm, ChannelType, FrozenChannelApiIdentity,
            FrozenChannelApiIdentityInput,
        },
        enums::{BillingMode, RequestOperation, UpstreamOutcome},
        provider::ProviderCredentialSummary,
        request_evidence::{
            ChannelApiSelectionReason, EvidenceEnvelopeV15, EvidenceEnvelopeV15Input,
            FrozenRequestPatchSnapshot, RequestRecord, RequestTiming, RequestTimingInput,
            SelectedChannelApiSnapshot, build_initial_cost_fact,
        },
        request_patch::evaluate_request_patch_variants_for_channel,
        usage::{UsageFact, UsageFinality, UsageObservation, UsageProducerProfile},
    };

    fn admit(record: RequestRecord, events: Vec<DiagnosticEventV4>) -> EvidenceEnvelopeV15 {
        let usage = record.timing().upstream_request_sent_at.map(|_| {
            let contract = record
                .target()
                .unwrap()
                .channel_api
                .as_ref()
                .unwrap()
                .identity()
                .request_contract();
            let profile =
                UsageProducerProfile::for_request(contract.wire_protocol(), record.operation())
                    .unwrap();
            UsageFact::freeze(UsageObservation::dispatched(profile), UsageFinality::Final)
                .unwrap()
                .fact
        });
        let billing = record.timing().upstream_request_sent_at.map(|timestamp| {
            crate::request_evidence::BillingContextSnapshot::try_new(
                timestamp,
                BillingMode::Free,
                None,
                None,
                None,
            )
            .unwrap()
        });
        let cost =
            build_initial_cost_fact(&record, usage.as_ref(), billing.as_ref(), None).unwrap();
        EvidenceEnvelopeV15::try_new(EvidenceEnvelopeV15Input {
            request_record: record,
            usage_fact: usage,
            billing_context: billing,
            rating_context: None,
            initial_cost_fact: cost,
            usd_initial_capture: None,
            terminal_credit: None,
            diagnostic_events: events,
            artifact_initial_manifests: vec![],
        })
        .unwrap()
    }

    #[test]
    fn full_union_fixture_uses_the_current_record_api_versions_and_credential() {
        let mut input = crate::request_evidence::record::tests::input();
        let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 201,
            provider_version_id: 202,
            model_id: 301,
            model_version_id: 302,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let credential = ProviderCredentialSummary {
            id: 501,
            provider_id: 201,
            credential_form: ChannelCredentialForm::ApiKey,
            description: None,
            key_prefix: "sk-test".into(),
            key_last4: "test".into(),
            is_enabled: true,
            created_at: 0,
            updated_at: 0,
        };
        let patch = FrozenRequestPatchSnapshot::capture(
            identity,
            &evaluate_request_patch_variants_for_channel(
                &[],
                201,
                ChannelType::Openai,
                ApiRequestContractId::Responses,
                Some(301),
                None,
            ),
        )
        .unwrap();
        let target = input.target.as_mut().unwrap();
        target.provider.id = 201;
        target.provider.version_id = 202;
        target.model.id = 301;
        target.model.version_id = 302;
        target.channel_api = Some(
            SelectedChannelApiSnapshot::try_new(
                identity,
                ChannelApiSelectionReason::ChannelDefault,
                Some(&credential),
                Some(patch),
            )
            .unwrap(),
        );
        let record = RequestRecord::try_new(input).unwrap();
        let events = DiagnosticCollectorV4::full_non_patch_contract_for_record_for_test(
            &record,
            "fixture-target",
        )
        .into_events();
        assert!(events.len() >= 32);
        assert!(events.iter().any(|event| matches!(event.detail(), DiagnosticDetailV4::ChannelApiSelected(detail) if detail.identity == identity)));
        assert!(events.iter().any(|event| matches!(event.detail(), DiagnosticDetailV4::ProviderKeySelected(detail) if detail.provider_key_id == 501)));
        assert_eq!(admit(record, events).schema_version(), 15);
    }

    #[test]
    fn full_union_local_directory_fixture_has_no_invented_execution_or_financial_facts() {
        let mut input = crate::request_evidence::record::tests::input();
        input.operation = RequestOperation::ModelsList;
        input.target = None;
        input.upstream = None;
        input.requested_model_name = None;
        input.base_requested_model_name = None;
        input.upstream_outcome = UpstreamOutcome::NotDispatched;
        input.timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1000,
            total_duration_ms: 10,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .unwrap();
        let record = RequestRecord::try_new(input).unwrap();
        let events = DiagnosticCollectorV4::full_non_patch_contract_for_record_for_test(
            &record,
            "fixture-target",
        )
        .into_events();
        assert!(events.len() >= 32);
        assert!(!events.iter().any(|event| matches!(
            event.detail(),
            DiagnosticDetailV4::ChannelApiSelected(_) | DiagnosticDetailV4::ProviderKeySelected(_)
        )));
        let envelope = admit(record, events);
        assert!(envelope.usage_fact().is_none());
        assert!(envelope.initial_cost_fact().is_none());
        assert!(envelope.usd_initial_capture().is_none());
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn full_transform_batch_for_test(
    segment: TransformSegmentV3,
) -> Vec<DiagnosticDetailV4> {
    let phases = [
        TransformPhase::RequestDecode,
        TransformPhase::RequestEncode,
        TransformPhase::ResponseObserve,
        TransformPhase::ResponseDecode,
        TransformPhase::ResponseEncode,
        TransformPhase::StreamDecode,
        TransformPhase::StreamEncode,
    ];
    let semantics = [
        TransformSemanticUnit::RequestEnvelope,
        TransformSemanticUnit::ResponseEnvelope,
        TransformSemanticUnit::StreamFrame,
        TransformSemanticUnit::TopKParameter,
        TransformSemanticUnit::ToolDefinitions,
    ];
    let mut details = (0..MAX_TRANSFORM_ISSUE_EVENTS_PER_SEGMENT_V4)
        .map(|index| {
            DiagnosticDetailV4::TransformIssueGrouped(TransformIssueDetailV3 {
                segment,
                phase: phases[index % phases.len()],
                semantic_unit: semantics[index / phases.len()],
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Drop,
                reason_code: TransformReasonCode::UnsupportedContent,
                occurrence_count: 1,
                first_internal_sequence: u64::try_from(index + 1).unwrap(),
                failure_origin: None,
            })
        })
        .collect::<Vec<_>>();
    details.push(DiagnosticDetailV4::TransformSegmentSummarized(
        TransformSegmentSummaryDetailV3 {
            segment,
            total_fact_count: 32,
            internal_retained_count: 32,
            internal_dropped_count: 0,
            issue_group_retained_count: 32,
            omitted_fatal_issue_fact_count: 0,
            omitted_reject_issue_fact_count: 0,
            omitted_major_loss_issue_fact_count: 0,
            omitted_observation_degraded_issue_fact_count: 0,
            omitted_minor_loss_issue_fact_count: 0,
            passthrough_count: 0,
            lossless_count: 0,
            controlled_loss_minor_count: 32,
            controlled_loss_major_count: 0,
            explicit_reject_count: 0,
            fatal_error_count: 0,
            observation_degraded_count: 0,
            highest_outcome: TransformOutcomeKind::ControlledLossMinor,
        },
    ));
    details
}

fn replace_true(value: &mut bool) -> bool {
    std::mem::replace(value, true)
}

fn patch_omission_category(detail: &DiagnosticDetailV4) -> Option<PatchOmissionCategory> {
    match detail {
        DiagnosticDetailV4::PatchRuleApplied(_) => Some(PatchOmissionCategory::Applied),
        DiagnosticDetailV4::PatchRuleOverridden(_) => Some(PatchOmissionCategory::Overridden),
        DiagnosticDetailV4::PatchConflict(_) => Some(PatchOmissionCategory::Conflict),
        _ => None,
    }
}

pub(super) fn validate_transform_batch(
    segment: TransformSegmentV3,
    details: &[DiagnosticDetailV4],
) -> Result<(), DiagnosticValidationError> {
    if details.is_empty() || details.len() > MAX_TRANSFORM_EVENTS_PER_SEGMENT_V4 {
        return Err(invalid("transform.batch", "must contain one to 34 events"));
    }
    let Some(DiagnosticDetailV4::TransformSegmentSummarized(summary)) = details.last() else {
        return Err(invalid(
            "transform.batch",
            "Segment Summary must be the final event",
        ));
    };
    if summary.segment != segment {
        return Err(invalid(
            "transform.segment",
            "batch and Segment Summary do not match",
        ));
    }
    summary.validate()?;

    let mut issue_occurrences = 0_u64;
    let mut previous_sequence = None;
    let mut failure_origin_count = 0_usize;
    for detail in &details[..details.len() - 1] {
        let DiagnosticDetailV4::TransformIssueGrouped(issue) = detail else {
            return Err(invalid(
                "transform.batch",
                "only grouped Issues may precede Segment Summary",
            ));
        };
        issue.validate()?;
        if issue.segment != segment {
            return Err(invalid(
                "transform.segment",
                "Issue and batch segment do not match",
            ));
        }
        if previous_sequence.is_some_and(|value| value >= issue.first_internal_sequence) {
            return Err(invalid(
                "transform.issue.first_internal_sequence",
                "Issues must be ordered by first internal sequence",
            ));
        }
        previous_sequence = Some(issue.first_internal_sequence);
        issue_occurrences = issue_occurrences.saturating_add(issue.occurrence_count);
        failure_origin_count += usize::from(issue.failure_origin.is_some());
    }
    if failure_origin_count > 1 {
        return Err(invalid(
            "transform.issue.failure_origin",
            "at most one Issue per segment may carry failure origin",
        ));
    }
    if usize::try_from(summary.issue_group_retained_count).ok() != Some(details.len() - 1) {
        return Err(invalid(
            "transform.issue_group_retained_count",
            "must equal the grouped Issue event count",
        ));
    }
    let critical_fact_count = summary
        .controlled_loss_minor_count
        .saturating_add(summary.controlled_loss_major_count)
        .saturating_add(summary.explicit_reject_count)
        .saturating_add(summary.fatal_error_count)
        .saturating_add(summary.observation_degraded_count);
    if issue_occurrences.saturating_add(summary.omitted_issue_fact_count()) != critical_fact_count {
        return Err(invalid(
            "transform.issue_counts",
            "retained occurrences plus omissions must equal critical outcome facts",
        ));
    }
    Ok(())
}

fn validate_collection_input(
    request_id: &RequestRecordId,
    occurred_after_ms: i64,
) -> Result<(), DiagnosticValidationError> {
    RequestRecordId::parse(request_id.as_str())
        .map_err(|_| invalid("event.request_id", "must be a canonical UUID"))?;
    if occurred_after_ms < 0 {
        return Err(invalid("event.occurred_after_ms", "must be non-negative"));
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
fn channel_identity_for_test() -> crate::channel::FrozenChannelApiIdentity {
    crate::channel::FrozenChannelApiIdentity::try_from(
        crate::channel::FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 11,
            model_id: 2,
            model_version_id: 22,
            api: crate::channel::ChannelApiIdentity {
                channel_type: crate::channel::ChannelType::Openai,
                api_id: crate::channel::ChannelApiId::Responses,
            },
            request_contract: crate::channel::ApiRequestContractId::Responses,
            rules_version: crate::channel::CHANNEL_RULES_VERSION,
        },
    )
    .expect("frozen API test identity")
}
