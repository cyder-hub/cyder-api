//! Single-result management records, separate from request and financial facts.
use crate::user::{UserIdentity, UserRole};
use serde::Serialize;
use thiserror::Error;

pub mod records;

/// Current server-verified management identity. Records store only its User ID;
/// the role and canonical username authorize the current request.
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

/// Authorization is applied before database counts, details and options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationReadScope {
    reader: OperationActor,
}

impl OperationReadScope {
    pub fn from_verified_actor(reader: OperationActor) -> Self {
        Self { reader }
    }

    pub fn allows_record_kind(&self, kind: records::OperationKind) -> bool {
        self.reader
            .role()
            .allows(crate::user::UserOperation::OperationAuditRead)
            && kind.readable_by(self.reader.role())
    }

    pub fn permitted_record_kinds(&self) -> impl Iterator<Item = records::OperationKind> + '_ {
        records::OperationKind::ALL
            .iter()
            .copied()
            .filter(|kind| self.allows_record_kind(*kind))
    }

    pub fn reader(&self) -> &OperationActor {
        &self.reader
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
    #[error("operation is outside the verified actor's permission")]
    Forbidden,
}

#[cfg(test)]
mod tests;
