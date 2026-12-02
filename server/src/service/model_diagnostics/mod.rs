//! Formal model-diagnostic planning support shared by Manager and proxy owners.

mod credential;
mod identity;
pub(crate) mod planner;
pub(crate) mod target;

pub(crate) use credential::{
    DiagnosticCredentialError, DiagnosticExecutionAuthority, DiagnosticExecutionCredential,
};
pub(crate) use identity::{
    ConfiguredApiKeyIdentityResolver, DiagnosticConsumerIdentity, DiagnosticConsumerIdentityError,
    DiagnosticConsumerIdentityResolver, DiagnosticConsumerIdentityUnavailable,
};

use std::sync::Arc;

use async_trait::async_trait;
use cyder_database::runtime::DatabaseRuntime;

pub(crate) struct ModelDiagnosticsRuntime {
    identity: ConfiguredApiKeyIdentityResolver,
    authority: DiagnosticExecutionAuthority,
}

impl ModelDiagnosticsRuntime {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self {
            identity: ConfiguredApiKeyIdentityResolver::new(database),
            authority: DiagnosticExecutionAuthority::new(),
        }
    }

    pub(crate) fn authority(&self) -> &DiagnosticExecutionAuthority {
        &self.authority
    }
}

#[async_trait]
impl DiagnosticConsumerIdentityResolver for ModelDiagnosticsRuntime {
    async fn resolve(
        &self,
        now_ms: i64,
    ) -> Result<DiagnosticConsumerIdentity, DiagnosticConsumerIdentityError> {
        self.identity.resolve(now_ms).await
    }
}
