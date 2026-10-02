//! Role changes are independent of ordinary User updates and credential writes.

use crate::auth::UserCredentialState;

use super::{UserError, UserRole, UserRoot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpectedUserRevisions {
    pub revision: i64,
    pub credential_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserRoleChangePlan {
    Noop,
    Change {
        expected: ExpectedUserRevisions,
        next: UserRoot,
        next_credential_revision: i64,
    },
}

impl UserRoot {
    /// Persistence must apply this plan with a new credential epoch and revoke
    /// all target sessions in the same locked transaction. A no-op is returned
    /// only after both expected revisions and the target identity are checked.
    pub fn plan_role_change(
        &self,
        credential: &UserCredentialState,
        expected: ExpectedUserRevisions,
        target_role: UserRole,
        now_ms: i64,
    ) -> Result<UserRoleChangePlan, UserError> {
        if self.role.is_admin() || target_role.is_admin() {
            return Err(UserError::AdministratorTarget);
        }
        if credential.user_id() != self.id
            || credential.role() != self.role
            || credential.is_enabled() != self.is_enabled
        {
            return Err(UserError::InvalidState);
        }
        if expected.revision != self.revision {
            return Err(UserError::RevisionConflict);
        }
        if expected.credential_revision != credential.credential_revision() {
            return Err(UserError::CredentialRevisionConflict);
        }
        if now_ms < self.updated_at
            || (target_role == UserRole::Manager && !credential.has_password())
        {
            return Err(UserError::InvalidState);
        }
        if self.role == target_role {
            return Ok(UserRoleChangePlan::Noop);
        }
        let mut next = self.clone();
        next.role = target_role;
        next.revision = self.revision.checked_add(1).ok_or(UserError::Overflow)?;
        next.updated_at = now_ms;
        Ok(UserRoleChangePlan::Change {
            expected,
            next,
            next_credential_revision: credential
                .credential_revision()
                .checked_add(1)
                .ok_or(UserError::Overflow)?,
        })
    }
}
