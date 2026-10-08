use serde::{Deserialize, Serialize};

use crate::request_evidence::RequestRecordId;

use super::{AuditedOperation, OperationAuditError, OperationBoundary, OperationId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationPhase {
    Started,
    Committed,
    RuntimeSynchronized,
    CommittedSyncFailed,
    AccessAuthorized,
    ReadStarted,
    ReadCompleted,
    ReadInterrupted,
    Succeeded,
    Failed,
    Denied,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationResult {
    Accepted,
    Committed,
    Completed,
    Authorized,
    Interrupted,
    Conflict,
    InvalidInput,
    NotFound,
    Forbidden,
    StorageUnavailable,
    RuntimeSyncFailed,
    TransportFailed,
    TimedOut,
    Cancelled,
    Unknown,
}

impl OperationPhase {
    fn accepts_result(self, result: OperationResult) -> bool {
        use OperationResult::*;
        match self {
            Self::Started | Self::ReadStarted => result == Accepted,
            Self::Committed => result == Committed,
            Self::RuntimeSynchronized | Self::Succeeded | Self::ReadCompleted => {
                result == Completed
            }
            Self::CommittedSyncFailed => result == RuntimeSyncFailed,
            Self::AccessAuthorized => result == Authorized,
            Self::ReadInterrupted => {
                matches!(result, Interrupted | Cancelled | TimedOut | TransportFailed)
            }
            Self::Denied => matches!(result, Forbidden | InvalidInput | NotFound | Conflict),
            Self::Failed => matches!(
                result,
                Conflict
                    | InvalidInput
                    | NotFound
                    | StorageUnavailable
                    | TransportFailed
                    | TimedOut
                    | Cancelled
                    | RuntimeSyncFailed
            ),
            Self::Unknown => result == Unknown,
        }
    }
}

/// A checked immutable stage. Sequence is the per-operation idempotency key;
/// retrying an append cannot replace the existing stage with another result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OperationStage {
    operation_id: OperationId,
    sequence: u32,
    phase: OperationPhase,
    result: OperationResult,
    occurred_at: i64,
    request_id: Option<RequestRecordId>,
}

impl OperationStage {
    pub fn first(
        operation: &AuditedOperation,
        phase: OperationPhase,
        result: OperationResult,
        occurred_at: i64,
        request_id: Option<RequestRecordId>,
    ) -> Result<Self, OperationAuditError> {
        if request_id
            .as_ref()
            .is_some_and(|request| RequestRecordId::parse(request.as_str()).is_err())
        {
            return Err(OperationAuditError::InvalidLink);
        }
        if operation.links().request_id.is_some()
            && request_id.is_some()
            && operation.links().request_id != request_id
        {
            return Err(OperationAuditError::InvalidLink);
        }
        let request_id = request_id.or_else(|| operation.links().request_id.clone());
        if matches!(
            operation.target(),
            super::OperationTarget::Unresolved { .. }
        ) && !matches!(phase, OperationPhase::Failed | OperationPhase::Denied)
        {
            return Err(OperationAuditError::InvalidTransition);
        }
        if operation.is_denied_attempt() && phase != OperationPhase::Denied {
            return Err(OperationAuditError::Forbidden);
        }
        let initial = match operation.kind().boundary() {
            OperationBoundary::DatabaseMutation => phase == OperationPhase::Committed,
            OperationBoundary::SensitiveAccess => matches!(
                phase,
                OperationPhase::AccessAuthorized | OperationPhase::ReadStarted
            ),
            OperationBoundary::ExternalCommand => phase == OperationPhase::Started,
        } || matches!(phase, OperationPhase::Failed | OperationPhase::Denied);
        if !initial || !phase.accepts_result(result) {
            return Err(OperationAuditError::InvalidTransition);
        }
        if occurred_at < operation.occurred_at() {
            return Err(OperationAuditError::InvalidState);
        }
        Ok(Self {
            operation_id: operation.id(),
            sequence: 0,
            phase,
            result,
            occurred_at,
            request_id,
        })
    }

    pub fn follow(
        &self,
        phase: OperationPhase,
        result: OperationResult,
        occurred_at: i64,
        request_id: Option<RequestRecordId>,
    ) -> Result<Self, OperationAuditError> {
        if request_id
            .as_ref()
            .is_some_and(|request| RequestRecordId::parse(request.as_str()).is_err())
        {
            return Err(OperationAuditError::InvalidLink);
        }
        use OperationPhase::*;
        let allowed = match self.phase {
            Committed => matches!(phase, RuntimeSynchronized | CommittedSyncFailed),
            Started => matches!(phase, Succeeded | Failed | Unknown),
            AccessAuthorized => matches!(phase, ReadStarted | ReadInterrupted),
            ReadStarted => matches!(phase, ReadCompleted | ReadInterrupted),
            _ => false,
        };
        if !allowed || !phase.accepts_result(result) {
            return Err(OperationAuditError::InvalidTransition);
        }
        if occurred_at < self.occurred_at {
            return Err(OperationAuditError::InvalidState);
        }
        if self.request_id.is_some() && request_id.is_some() && self.request_id != request_id {
            return Err(OperationAuditError::InvalidLink);
        }
        Ok(Self {
            operation_id: self.operation_id,
            sequence: self
                .sequence
                .checked_add(1)
                .ok_or(OperationAuditError::InvalidState)?,
            phase,
            result,
            occurred_at,
            request_id: request_id.or_else(|| self.request_id.clone()),
        })
    }

    pub const fn operation_id(&self) -> OperationId {
        self.operation_id
    }
    pub const fn sequence(&self) -> u32 {
        self.sequence
    }
    pub const fn phase(&self) -> OperationPhase {
        self.phase
    }
    pub const fn result(&self) -> OperationResult {
        self.result
    }
    pub const fn occurred_at(&self) -> i64 {
        self.occurred_at
    }
    pub fn request_id(&self) -> Option<&RequestRecordId> {
        self.request_id.as_ref()
    }
}
