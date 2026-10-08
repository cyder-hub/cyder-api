//! Explicit source for the shared Key writer. Personal commands are admitted
//! only by the current owner's session; management commands require evidence.

use super::{DatabaseMutationAudit, mutation::MutationAudit};
use crate::error::PersistenceError;
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};

#[derive(Clone)]
pub enum UserKeyAudit {
    Management(DatabaseMutationAudit),
    Personal {
        user_id: i64,
        session_id: i64,
        credential_epoch: String,
    },
    #[cfg(any(test, feature = "test-support"))]
    HistoricalFixture,
}

impl UserKeyAudit {
    pub(crate) fn require(
        &self,
        kinds: &[OperationKind],
        user_id: i64,
        key_id: i64,
        revision: i64,
        summary: &AuditSummary,
    ) -> Result<(), PersistenceError> {
        match self {
            Self::Management(audit) => {
                let required = MutationAudit::Required(audit.clone());
                required.require_one_of(
                    kinds,
                    OperationTarget::UserKey {
                        user_id,
                        id: key_id,
                    },
                    Some(revision),
                )?;
                required.require_summary(summary)
            }
            Self::Personal {
                user_id: actual, ..
            } if *actual == user_id
                && kinds.iter().all(|kind| {
                    matches!(
                        kind,
                        OperationKind::UserKeyCreate
                            | OperationKind::UserKeyRotate
                            | OperationKind::UserKeyRevoke
                    )
                }) =>
            {
                Ok(())
            }
            #[cfg(any(test, feature = "test-support"))]
            Self::HistoricalFixture => Ok(()),
            _ => Err(PersistenceError::ParamInvalid(Some(
                "Key source does not match the owner or command".into(),
            ))),
        }
    }
}

macro_rules! validate_personal_key_source {
    ($connection:expr, $source:expr, $user_id:expr, $now_ms:expr) => {
        if let $crate::operation_audit::UserKeyAudit::Personal { user_id, session_id, credential_epoch } = &$source {
            if *user_id != $user_id { return Err($crate::error::PersistenceError::ParamInvalid(None).into()); }
            // Serialize against role/epoch conversion, disable and logout-all.
            let owner = diesel_async::RunQueryDsl::execute(
                diesel::sql_query("UPDATE users SET updated_at=updated_at WHERE id=$1 AND is_enabled=TRUE AND credential_epoch=$2")
                    .bind::<diesel::sql_types::BigInt,_>(*user_id)
                    .bind::<diesel::sql_types::Text,_>(credential_epoch), &mut *$connection,
            ).await?;
            let session = diesel_async::RunQueryDsl::execute(
                diesel::sql_query("UPDATE user_auth_session SET last_rotated_at=last_rotated_at WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                    .bind::<diesel::sql_types::BigInt,_>(*session_id)
                    .bind::<diesel::sql_types::BigInt,_>(*user_id)
                    .bind::<diesel::sql_types::Text,_>(credential_epoch)
                    .bind::<diesel::sql_types::BigInt,_>($now_ms / 1_000), &mut *$connection,
            ).await?;
            if owner != 1 || session != 1 { return Err($crate::error::PersistenceError::ParamInvalid(None).into()); }
        }
    };
}
pub(crate) use validate_personal_key_source;

macro_rules! append_user_key_audit {
    ($connection:expr, $source:expr) => {
        if let $crate::operation_audit::UserKeyAudit::Management(audit) = &$source {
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
pub(crate) use append_user_key_audit;
