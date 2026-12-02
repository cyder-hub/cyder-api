use crate::usage::observation::UsageIssueReason;
use std::collections::BTreeSet;

use crate::{enums::ExecutionStage, request_evidence::RequestRecordId};

use super::{
    contract::{
        DiagnosticScope, DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS, MAX_PATCH_DETAIL_EVENTS,
        MAX_PATCH_LAYER_EVENTS, MAX_RECORDED_DECISION_EVENTS, invalid,
    },
    detail::{
        CollectionTruncatedDetail, DiagnosticDetail, PatchConflictDetail, PatchRuleAppliedDetail,
        PatchRuleOverriddenDetail,
    },
    event::DiagnosticEvent,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PatchOmissionCategory {
    Applied,
    Overridden,
    Conflict,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OmissionAccumulator {
    first_stage: Option<ExecutionStage>,
    first_occurred_after_ms: Option<i64>,
    omitted: u64,
    omitted_applied: u64,
    omitted_overridden: u64,
    omitted_conflict: u64,
}

impl OmissionAccumulator {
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
pub struct DiagnosticCollector {
    request_id: RequestRecordId,
    events: Vec<DiagnosticEvent>,
    observed: u64,
    seen_channel: bool,
    seen_governance: bool,
    seen_provider_key: bool,
    seen_billing: bool,
    seen_patch_evaluation: bool,
    patch_layer_events: usize,
    seen_patch_layer_origins: BTreeSet<&'static str>,
    patch_detail_events: usize,
    seen_usage_reasons: BTreeSet<UsageIssueReason>,
    omissions: OmissionAccumulator,
}

impl DiagnosticCollector {
    pub fn new(request_id: RequestRecordId) -> Self {
        Self {
            request_id,
            events: Vec::with_capacity(MAX_DIAGNOSTIC_EVENTS),
            observed: 0,
            seen_channel: false,
            seen_governance: false,
            seen_provider_key: false,
            seen_billing: false,
            seen_patch_evaluation: false,
            patch_layer_events: 0,
            seen_patch_layer_origins: BTreeSet::new(),
            patch_detail_events: 0,
            seen_usage_reasons: BTreeSet::new(),
            omissions: OmissionAccumulator::default(),
        }
    }

    pub fn try_record(
        &mut self,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetail,
    ) -> Result<bool, DiagnosticValidationError> {
        if matches!(detail, DiagnosticDetail::CollectionTruncated(_)) {
            return Err(invalid(
                "event.detail",
                "COLLECTION_TRUNCATED is collector-owned",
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
        if !within_domain_budget || self.events.len() >= MAX_RECORDED_DECISION_EVENTS {
            self.omissions.omit(stage, occurred_after_ms, category);
            return Ok(false);
        }

        let event = DiagnosticEvent::try_new(
            self.request_id.clone(),
            self.events.len() + 1,
            stage,
            occurred_after_ms,
            detail,
        )?;
        self.events.push(event);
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
        C: IntoIterator<Item = PatchConflictDetail>,
        A: IntoIterator<Item = PatchRuleAppliedDetail>,
        O: IntoIterator<Item = PatchRuleOverriddenDetail>,
    {
        for detail in conflicts {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetail::PatchConflict(detail),
            )?;
        }
        for detail in applied {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetail::PatchRuleApplied(detail),
            )?;
        }
        for detail in overridden {
            self.try_record(
                stage,
                occurred_after_ms,
                DiagnosticDetail::PatchRuleOverridden(detail),
            )?;
        }
        Ok(())
    }

    pub fn into_events(mut self) -> Vec<DiagnosticEvent> {
        if self.omissions.omitted == 0 {
            return self.events;
        }

        let detail = CollectionTruncatedDetail {
            limit: MAX_DIAGNOSTIC_EVENTS as u32,
            observed: self.observed,
            recorded: self.events.len() as u32,
            omitted: self.omissions.omitted,
            omitted_applied: self.omissions.omitted_applied,
            omitted_overridden: self.omissions.omitted_overridden,
            omitted_conflict: self.omissions.omitted_conflict,
        };
        let event = DiagnosticEvent::try_new(
            self.request_id,
            self.events.len() + 1,
            self.omissions
                .first_stage
                .unwrap_or(ExecutionStage::Receive),
            self.omissions.first_occurred_after_ms.unwrap_or_default(),
            DiagnosticDetail::CollectionTruncated(detail),
        )
        .expect("collector-owned truncation detail must satisfy the decision contract");
        self.events.push(event);
        self.events
    }

    fn reserve_domain_slot(
        &mut self,
        detail: &DiagnosticDetail,
    ) -> Result<bool, DiagnosticValidationError> {
        let duplicate = match detail.scope() {
            DiagnosticScope::ChannelApi => replace_true(&mut self.seen_channel),
            DiagnosticScope::UserGovernance => replace_true(&mut self.seen_governance),
            DiagnosticScope::ProviderKey => replace_true(&mut self.seen_provider_key),
            DiagnosticScope::RequestPatch => false,
            DiagnosticScope::Usage => {
                let DiagnosticDetail::UsageObservationDegraded(detail) = detail else {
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
            DiagnosticScope::Billing => replace_true(&mut self.seen_billing),
            DiagnosticScope::Evidence => unreachable!("manual truncation is rejected first"),
        };
        if duplicate {
            return Err(invalid(
                "event.scope",
                "only one non-Patch decision is allowed per scope",
            ));
        }

        match detail {
            DiagnosticDetail::PatchEvaluated(_) => {
                if replace_true(&mut self.seen_patch_evaluation) {
                    return Err(invalid(
                        "patch.evaluation",
                        "only one evaluation event is allowed",
                    ));
                }
            }
            DiagnosticDetail::PatchLayer(detail) => {
                if self.patch_layer_events >= MAX_PATCH_LAYER_EVENTS {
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
            DiagnosticDetail::PatchRuleApplied(_)
            | DiagnosticDetail::PatchRuleOverridden(_)
            | DiagnosticDetail::PatchConflict(_) => {
                if self.patch_detail_events >= MAX_PATCH_DETAIL_EVENTS {
                    return Ok(false);
                }
                self.patch_detail_events += 1;
            }
            _ => {}
        }
        Ok(true)
    }
}

fn replace_true(value: &mut bool) -> bool {
    std::mem::replace(value, true)
}

fn patch_omission_category(detail: &DiagnosticDetail) -> Option<PatchOmissionCategory> {
    match detail {
        DiagnosticDetail::PatchRuleApplied(_) => Some(PatchOmissionCategory::Applied),
        DiagnosticDetail::PatchRuleOverridden(_) => Some(PatchOmissionCategory::Overridden),
        DiagnosticDetail::PatchConflict(_) => Some(PatchOmissionCategory::Conflict),
        _ => None,
    }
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
