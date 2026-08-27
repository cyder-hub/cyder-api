use serde::Serialize;

use crate::{domain::request_evidence::RequestRecordId, schema::enum_def::ExecutionStage};

use super::{
    contract::{
        DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, DiagnosticEventKindV3, DiagnosticScopeV3,
        DiagnosticSummaryV1, DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V3, invalid,
    },
    detail::DiagnosticDetailV3,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct DiagnosticEventV3 {
    request_id: RequestRecordId,
    sequence: u16,
    scope: DiagnosticScopeV3,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV3,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: DiagnosticSummaryV1,
    detail: DiagnosticDetailV3,
}

impl DiagnosticEventV3 {
    pub(super) fn try_new(
        request_id: RequestRecordId,
        sequence: usize,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV3,
    ) -> Result<Self, DiagnosticValidationError> {
        if !(1..=MAX_DIAGNOSTIC_EVENTS_V3).contains(&sequence) {
            return Err(invalid("event.sequence", "must be in 1..=128"));
        }
        if occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }
        detail.validate()?;
        let scope = detail.scope();
        let kind = detail.kind();
        let summary = detail.summary();
        Ok(Self {
            request_id,
            sequence: sequence as u16,
            scope,
            stage,
            kind,
            event_schema_version: DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3,
            occurred_after_ms,
            summary,
            detail,
        })
    }

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn sequence(&self) -> u16 {
        self.sequence
    }

    pub(crate) const fn scope(&self) -> DiagnosticScopeV3 {
        self.scope
    }

    pub(crate) const fn stage(&self) -> ExecutionStage {
        self.stage
    }

    pub(crate) const fn kind(&self) -> DiagnosticEventKindV3 {
        self.kind
    }

    pub(crate) const fn event_schema_version(&self) -> u16 {
        self.event_schema_version
    }

    pub(crate) const fn occurred_after_ms(&self) -> i64 {
        self.occurred_after_ms
    }

    pub(crate) fn summary(&self) -> &DiagnosticSummaryV1 {
        &self.summary
    }

    pub(crate) fn detail(&self) -> &DiagnosticDetailV3 {
        &self.detail
    }

    #[cfg(test)]
    pub(crate) fn set_request_id_for_test(&mut self, request_id: RequestRecordId) {
        self.request_id = request_id;
    }

    #[cfg(test)]
    pub(crate) fn set_sequence_for_test(&mut self, sequence: u16) {
        self.sequence = sequence;
    }

    #[cfg(test)]
    pub(crate) fn set_scope_for_test(&mut self, scope: DiagnosticScopeV3) {
        self.scope = scope;
    }

    #[cfg(test)]
    pub(crate) fn set_schema_version_for_test(&mut self, schema_version: u16) {
        self.event_schema_version = schema_version;
    }
}
