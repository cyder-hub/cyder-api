//! Formal model-diagnostic planning support shared by Manager and proxy owners.

mod credential;
pub(crate) mod planner;
pub(crate) mod target;

use crate::service::operation_audit::VerifiedOperationActor;
pub(crate) use credential::{
    DiagnosticCredentialError, DiagnosticExecutionAuthority, DiagnosticExecutionCredential,
};
use cyder_domain::user::{UserIdentity, UserOperation};

#[derive(Clone, Debug)]
pub(crate) struct DiagnosticActor(UserIdentity);

impl DiagnosticActor {
    pub(crate) fn from_verified(actor: &VerifiedOperationActor) -> Option<Self> {
        matches!(
            actor.permission(),
            UserOperation::DiagnosticsExecute | UserOperation::ProviderManagement
        )
        .then(|| Self(actor.actor().identity().clone()))
    }

    pub(crate) fn identity(&self) -> &UserIdentity {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn for_test(user_id: i64) -> Self {
        Self(UserIdentity::try_new(user_id, "diagnostic-test").unwrap())
    }
}

pub(crate) struct ModelDiagnosticsRuntime {
    authority: DiagnosticExecutionAuthority,
}

impl ModelDiagnosticsRuntime {
    pub(crate) fn new() -> Self {
        Self {
            authority: DiagnosticExecutionAuthority::new(),
        }
    }

    pub(crate) fn authority(&self) -> &DiagnosticExecutionAuthority {
        &self.authority
    }
}
