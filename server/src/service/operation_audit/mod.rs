//! Session-derived authorization and independent best-effort result records.

mod read;
mod records;
mod result_record;
pub(crate) use result_record::{CommittedChanges, ResultFailure, ResultRecord};

use std::sync::Arc;

use cyder_database::{
    operation_audit::OperationAuditRepositoryError, runtime::DatabaseRuntime,
    user_auth::AuthRequestContext,
};
use cyder_domain::{
    operation_audit::{OperationActor, OperationAuditError, OperationReadScope},
    user::{UserIdentity, UserOperation},
};
use thiserror::Error;

/// No Deserialize and no public fields: HTTP input cannot supply an actor or
/// widen the operation accepted by the current session's authorization check.
#[derive(Clone, Debug)]
pub(crate) struct VerifiedOperationActor {
    actor: OperationActor,
    permission: UserOperation,
}

impl VerifiedOperationActor {
    #[cfg(test)]
    pub(crate) fn from_test_context(
        context: &AuthRequestContext,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        Self::from_authorized_context(context, permission)
    }

    pub(in crate::service) fn from_authorized_context(
        context: &AuthRequestContext,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        if !context.role.allows(permission) {
            return Err(OperationAuditError::Forbidden);
        }
        let identity = UserIdentity::try_new(context.user_id, context.username.as_str())
            .map_err(|_| OperationAuditError::InvalidId)?;
        Self::from_verified_identity(identity, context.role, permission)
    }

    /// Internal identity admission for the password + single-use recovery-code
    /// path, which has no browser session yet. Its caller verifies both factors
    /// and the repository repeats current owner/epoch checks in the transaction.
    pub(in crate::service) fn from_verified_identity(
        identity: UserIdentity,
        role: cyder_domain::user::UserRole,
        permission: UserOperation,
    ) -> Result<Self, OperationAuditError> {
        if !role.allows(permission) {
            return Err(OperationAuditError::Forbidden);
        }
        Ok(Self {
            actor: OperationActor::from_verified_identity(identity, role)?,
            permission,
        })
    }

    pub(crate) fn actor(&self) -> &OperationActor {
        &self.actor
    }

    pub(crate) const fn permission(&self) -> UserOperation {
        self.permission
    }
}

#[derive(Debug, Error)]
pub(crate) enum OperationAuditServiceError {
    #[error(transparent)]
    Domain(#[from] OperationAuditError),
    #[error(transparent)]
    Repository(#[from] OperationAuditRepositoryError),
}

pub(crate) struct OperationAuditService {
    database: Arc<DatabaseRuntime>,
    #[cfg(test)]
    record_write_fault: cyder_database::operation_audit::OperationRecordWriteFault,
    #[cfg(feature = "test-support")]
    observed_actors: std::sync::Mutex<std::collections::VecDeque<(OperationActor, UserOperation)>>,
}

impl OperationAuditService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self {
            database,
            #[cfg(test)]
            record_write_fault: Default::default(),
            #[cfg(feature = "test-support")]
            observed_actors: std::sync::Mutex::new(std::collections::VecDeque::new()),
        }
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn observe_verified_actor(&self, actor: &VerifiedOperationActor) {
        let mut observed = self.observed_actors.lock().unwrap();
        if observed.len() == 8 {
            observed.pop_front();
        }
        observed.push_back((actor.actor().clone(), actor.permission()));
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn take_observed_actors(&self) -> Vec<(OperationActor, UserOperation)> {
        self.observed_actors.lock().unwrap().drain(..).collect()
    }
}

#[cfg(test)]
mod tests;
