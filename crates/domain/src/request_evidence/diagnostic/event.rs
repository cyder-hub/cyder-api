use serde::{Deserialize, Serialize};

use crate::{enums::ExecutionStage, request_evidence::RequestRecordId};

use super::{
    contract::{
        DiagnosticEventKind, DiagnosticScope, DiagnosticSummary, DiagnosticValidationError,
        MAX_DIAGNOSTIC_EVENTS, invalid,
    },
    detail::DiagnosticDetail,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticEvent {
    request_id: RequestRecordId,
    sequence: u16,
    scope: DiagnosticScope,
    stage: ExecutionStage,
    kind: DiagnosticEventKind,
    occurred_after_ms: i64,
    summary: DiagnosticSummary,
    detail: DiagnosticDetail,
}

impl DiagnosticEvent {
    pub(super) fn try_new(
        request_id: RequestRecordId,
        sequence: usize,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetail,
    ) -> Result<Self, DiagnosticValidationError> {
        validate_request_id(&request_id)?;
        if !(1..=MAX_DIAGNOSTIC_EVENTS).contains(&sequence) {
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
            occurred_after_ms,
            summary,
            detail,
        })
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub const fn sequence(&self) -> u16 {
        self.sequence
    }

    pub const fn scope(&self) -> DiagnosticScope {
        self.scope
    }

    pub const fn stage(&self) -> ExecutionStage {
        self.stage
    }

    pub const fn kind(&self) -> DiagnosticEventKind {
        self.kind
    }

    pub const fn occurred_after_ms(&self) -> i64 {
        self.occurred_after_ms
    }

    pub fn summary(&self) -> &DiagnosticSummary {
        &self.summary
    }

    pub fn detail(&self) -> &DiagnosticDetail {
        &self.detail
    }
}

fn validate_request_id(request_id: &RequestRecordId) -> Result<(), DiagnosticValidationError> {
    RequestRecordId::parse(request_id.as_str())
        .map(|_| ())
        .map_err(|_| invalid("event.request_id", "must be a canonical UUID"))
}
