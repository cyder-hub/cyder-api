//! Explicit source for shared personal security commands. Ordinary Users keep
//! their existing self-service behavior; management identities require evidence.
//! The business transaction checks the locked owner, so this is not an opt-out.

use super::{DatabaseMutationAudit, mutation::MutationAudit};
use crate::error::PersistenceError;
use cyder_domain::{
    operation_audit::{AuditSummary, OperationKind, OperationTarget},
    user::UserRole,
};

#[derive(Clone)]
pub enum SelfSecurityAudit {
    Management(DatabaseMutationAudit),
    OrdinaryUser {
        user_id: i64,
    },
    #[cfg(any(test, feature = "test-support"))]
    HistoricalFixture,
}

impl SelfSecurityAudit {
    pub(crate) fn require(
        &self,
        kind: OperationKind,
        user_id: i64,
        role: UserRole,
        revision: Option<i64>,
        summary: &AuditSummary,
    ) -> Result<(), PersistenceError> {
        if !kind.is_self() {
            return Err(PersistenceError::ParamInvalid(None));
        }
        match self {
            Self::Management(audit)
                if audit.operation().actor().user_id() == user_id
                    && audit.operation().actor().role() == role =>
            {
                let required = MutationAudit::Required(audit.clone());
                required.require(kind, OperationTarget::User { id: user_id }, revision)?;
                required.require_summary(summary)
            }
            Self::OrdinaryUser { user_id: actual }
                if *actual == user_id && role == UserRole::User =>
            {
                Ok(())
            }
            #[cfg(any(test, feature = "test-support"))]
            Self::HistoricalFixture => Ok(()),
            _ => Err(PersistenceError::ParamInvalid(Some(
                "personal security source does not match its current owner".into(),
            ))),
        }
    }
}

macro_rules! append_self_security_audit {
    ($connection:expr, $audit:expr) => {
        if let $crate::operation_audit::SelfSecurityAudit::Management(audit) = &$audit {
            $crate::operation_audit::append_in_transaction(
                $connection,
                audit.operation(),
                audit.stage(),
            )
            .await
            .map_err($crate::operation_audit::mutation::audit_persistence_error)?;
        }
    };
}
pub(crate) use append_self_security_audit;
