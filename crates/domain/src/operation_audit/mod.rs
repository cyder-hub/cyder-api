//! Durable management-operation evidence, separate from request/financial facts.
//! Actor and operation roots deliberately have no HTTP deserializer. Application
//! code constructs them only after validating the current session; persistence
//! restores the same checked types from stored, frozen identity fields.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    request_evidence::RequestRecordId,
    user::{UserIdentity, UserRole},
};

mod contract;
mod stage;

pub use contract::{AuditSummary, OperationBoundary, OperationKind, OperationTarget, TargetKind};
pub use stage::{OperationPhase, OperationResult, OperationStage};

pub const OPERATION_AUDIT_SCHEMA_VERSION: u32 = 1;

/// A dedicated operation identity. It is never a RequestRecord or ledger ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct OperationId(i64);

impl OperationId {
    pub fn new(value: i64) -> Result<Self, OperationAuditError> {
        if value <= 0 {
            return Err(OperationAuditError::InvalidId);
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for OperationId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        Self::new(i64::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// Frozen server-verified identity; no nickname, credentials, session tokens or
/// freely supplied display text. The canonical Username is already restricted.
///
/// ```compile_fail
/// use cyder_domain::operation_audit::OperationActor;
/// let actor: OperationActor = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OperationActor {
    identity: UserIdentity,
    role: UserRole,
}

impl OperationActor {
    pub fn from_verified_identity(
        identity: UserIdentity,
        role: UserRole,
    ) -> Result<Self, OperationAuditError> {
        if !role.can_enter_management() {
            return Err(OperationAuditError::Forbidden);
        }
        Ok(Self { identity, role })
    }

    pub fn identity(&self) -> &UserIdentity {
        &self.identity
    }

    pub const fn user_id(&self) -> i64 {
        self.identity.user_id()
    }

    pub const fn role(&self) -> UserRole {
        self.role
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationLinks {
    pub parent_operation_id: Option<OperationId>,
    pub request_id: Option<RequestRecordId>,
}

/// An immutable root. Updates become new stage rows, never root replacements.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AuditedOperation {
    id: OperationId,
    actor: OperationActor,
    kind: OperationKind,
    target: OperationTarget,
    summary: AuditSummary,
    occurred_at: i64,
    revision: Option<i64>,
    links: OperationLinks,
    schema_version: u32,
    denied: bool,
}

impl AuditedOperation {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: OperationId,
        actor: OperationActor,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        occurred_at: i64,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<Self, OperationAuditError> {
        if !actor.role().allows(kind.permission())
            || (kind.is_self() && target.user_id() != Some(actor.user_id()))
        {
            return Err(OperationAuditError::Forbidden);
        }
        Self::checked(
            id,
            actor,
            kind,
            target,
            summary,
            occurred_at,
            revision,
            links,
        )
    }

    /// Safe evidence for a rejected command. This does not grant execution:
    /// the only possible first stage is DENIED, even for an otherwise permitted
    /// actor (for example a rejected second-factor approval).
    #[allow(clippy::too_many_arguments)]
    pub fn denied_attempt(
        id: OperationId,
        actor: OperationActor,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        occurred_at: i64,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<Self, OperationAuditError> {
        let mut operation = Self::checked(
            id,
            actor,
            kind,
            target,
            summary,
            occurred_at,
            revision,
            links,
        )?;
        operation.denied = true;
        Ok(operation)
    }

    #[allow(clippy::too_many_arguments)]
    fn checked(
        id: OperationId,
        actor: OperationActor,
        kind: OperationKind,
        target: OperationTarget,
        summary: AuditSummary,
        occurred_at: i64,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<Self, OperationAuditError> {
        target.validate()?;
        if occurred_at < 0 || revision.is_some_and(|value| value < 0) {
            return Err(OperationAuditError::InvalidState);
        }
        if links.parent_operation_id == Some(id) {
            return Err(OperationAuditError::InvalidLink);
        }
        if links
            .request_id
            .as_ref()
            .is_some_and(|request| RequestRecordId::parse(request.as_str()).is_err())
        {
            return Err(OperationAuditError::InvalidLink);
        }
        if matches!(&target, OperationTarget::Unresolved { .. })
            != matches!(&summary, AuditSummary::Attempt { .. })
            || target.kind() != kind.target_kind()
            || !kind.accepts_summary(&summary)
        {
            return Err(OperationAuditError::ContractMismatch);
        }
        Ok(Self {
            id,
            actor,
            kind,
            target,
            summary,
            occurred_at,
            revision,
            links,
            schema_version: OPERATION_AUDIT_SCHEMA_VERSION,
            denied: false,
        })
    }

    pub const fn id(&self) -> OperationId {
        self.id
    }

    pub fn actor(&self) -> &OperationActor {
        &self.actor
    }

    pub const fn kind(&self) -> OperationKind {
        self.kind
    }

    pub fn target(&self) -> &OperationTarget {
        &self.target
    }

    pub fn summary(&self) -> &AuditSummary {
        &self.summary
    }

    pub const fn occurred_at(&self) -> i64 {
        self.occurred_at
    }

    pub const fn revision(&self) -> Option<i64> {
        self.revision
    }

    pub fn links(&self) -> &OperationLinks {
        &self.links
    }

    pub const fn is_denied_attempt(&self) -> bool {
        self.denied
    }
}

/// Authorization must be applied to the database scope before reading counts,
/// details or options. A manager can read other actors' granted business work,
/// but SELF_* records belong exclusively to the querying actor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationReadScope {
    reader: OperationActor,
}

impl OperationReadScope {
    pub fn from_verified_actor(reader: OperationActor) -> Self {
        Self { reader }
    }

    pub fn allows(&self, kind: OperationKind, actor_user_id: i64) -> bool {
        actor_user_id > 0
            && (self.reader.role().is_admin()
                || (self.reader.role().allows(kind.permission())
                    && (!kind.is_self() || actor_user_id == self.reader.user_id())))
    }

    pub fn reader(&self) -> &OperationActor {
        &self.reader
    }

    pub fn permitted_kinds(&self) -> impl Iterator<Item = OperationKind> + '_ {
        OperationKind::ALL
            .iter()
            .copied()
            .filter(|kind| self.allows(*kind, self.reader.user_id()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum OperationAuditError {
    #[error("operation identity is invalid")]
    InvalidId,
    #[error("operation target is invalid")]
    InvalidTarget,
    #[error("operation state or timestamp is invalid")]
    InvalidState,
    #[error("operation correlation is invalid")]
    InvalidLink,
    #[error("operation target or summary does not match its closed contract")]
    ContractMismatch,
    #[error("operation is outside the verified actor's permission")]
    Forbidden,
    #[error("operation stage transition is invalid")]
    InvalidTransition,
}

#[cfg(test)]
mod tests;
