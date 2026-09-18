use serde::{Deserialize, Serialize};

use crate::{enums::ExecutionStage, request_evidence::RequestRecordId};

use super::{
    contract::{
        DIAGNOSTIC_EVENT_SCHEMA_VERSION_V4, DiagnosticEventKindV4, DiagnosticScopeV4,
        DiagnosticSummaryV1, DiagnosticValidationError, MAX_DIAGNOSTIC_EVENTS_V4, invalid,
    },
    detail::DiagnosticDetailV4,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticEventV4 {
    request_id: RequestRecordId,
    sequence: u16,
    scope: DiagnosticScopeV4,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV4,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: DiagnosticSummaryV1,
    detail: DiagnosticDetailV4,
}

impl DiagnosticEventV4 {
    pub(super) fn try_new(
        request_id: RequestRecordId,
        sequence: usize,
        stage: ExecutionStage,
        occurred_after_ms: i64,
        detail: DiagnosticDetailV4,
    ) -> Result<Self, DiagnosticValidationError> {
        validate_request_id(&request_id)?;
        if !(1..=MAX_DIAGNOSTIC_EVENTS_V4).contains(&sequence) {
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
            event_schema_version: DIAGNOSTIC_EVENT_SCHEMA_VERSION_V4,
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

    pub const fn scope(&self) -> DiagnosticScopeV4 {
        self.scope
    }

    pub const fn stage(&self) -> ExecutionStage {
        self.stage
    }

    pub const fn kind(&self) -> DiagnosticEventKindV4 {
        self.kind
    }

    pub const fn event_schema_version(&self) -> u16 {
        self.event_schema_version
    }

    pub const fn occurred_after_ms(&self) -> i64 {
        self.occurred_after_ms
    }

    pub fn summary(&self) -> &DiagnosticSummaryV1 {
        &self.summary
    }

    pub fn detail(&self) -> &DiagnosticDetailV4 {
        &self.detail
    }

    pub(super) fn validate_persisted(
        &self,
        request_id: &RequestRecordId,
        expected_sequence: usize,
    ) -> Result<(), DiagnosticValidationError> {
        validate_request_id(request_id)?;
        if &self.request_id != request_id {
            return Err(invalid("event.request_id", "does not match the Timeline"));
        }
        if usize::from(self.sequence) != expected_sequence {
            return Err(invalid("event.sequence", "must be contiguous from one"));
        }
        if self.event_schema_version != DIAGNOSTIC_EVENT_SCHEMA_VERSION_V4 {
            return Err(invalid("event.schema_version", "is unsupported"));
        }
        if self.occurred_after_ms < 0 {
            return Err(invalid("event.occurred_after_ms", "must be non-negative"));
        }
        self.detail.validate()?;
        if self.scope != self.detail.scope()
            || self.kind != self.detail.kind()
            || self.summary != self.detail.summary()
        {
            return Err(invalid(
                "event.projection",
                "scope, kind, and summary must be derived from detail",
            ));
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_request_id_for_test(&mut self, request_id: RequestRecordId) {
        self.request_id = request_id;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_sequence_for_test(&mut self, sequence: u16) {
        self.sequence = sequence;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_scope_for_test(&mut self, scope: DiagnosticScopeV4) {
        self.scope = scope;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_schema_version_for_test(&mut self, schema_version: u16) {
        self.event_schema_version = schema_version;
    }
}

fn validate_request_id(request_id: &RequestRecordId) -> Result<(), DiagnosticValidationError> {
    RequestRecordId::parse(request_id.as_str())
        .map(|_| ())
        .map_err(|_| invalid("event.request_id", "must be a canonical UUID"))
}
