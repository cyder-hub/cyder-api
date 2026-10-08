use super::*;

/// Prepared evidence becomes COMMITTED only if the caller's business
/// transaction commits. There is no standalone persistence method.
#[derive(Clone, Debug)]
pub struct DatabaseMutationAudit {
    operation: AuditedOperation,
    stage: OperationStage,
}

impl DatabaseMutationAudit {
    pub fn new(operation: AuditedOperation) -> Result<Self, OperationAuditError> {
        let stage = OperationStage::first(
            &operation,
            OperationPhase::Committed,
            OperationResult::Committed,
            operation.occurred_at(),
            None,
        )?;
        Ok(Self { operation, stage })
    }

    pub fn operation(&self) -> &AuditedOperation {
        &self.operation
    }

    pub fn stage(&self) -> &OperationStage {
        &self.stage
    }
}

/// The fixture variant is absent from ordinary builds. Historical fixtures
/// predate audit storage and cannot stand in for audited production coverage.
#[derive(Clone, Debug)]
pub(crate) enum MutationAudit {
    Required(DatabaseMutationAudit),
    #[cfg(any(test, feature = "test-support"))]
    HistoricalFixture,
}

impl MutationAudit {
    pub(crate) fn require(
        &self,
        kind: OperationKind,
        target: OperationTarget,
        revision: Option<i64>,
    ) -> Result<(), PersistenceError> {
        self.require_one_of(&[kind], target, revision)
    }

    pub(crate) fn require_one_of(
        &self,
        kinds: &[OperationKind],
        target: OperationTarget,
        revision: Option<i64>,
    ) -> Result<(), PersistenceError> {
        match self {
            Self::Required(audit)
                if kinds.contains(&audit.operation.kind())
                    && audit.operation.target() == &target
                    && audit.operation.revision() == revision =>
            {
                Ok(())
            }
            Self::Required(_) => Err(PersistenceError::ParamInvalid(Some(
                "operation evidence does not match the business mutation".into(),
            ))),
            #[cfg(any(test, feature = "test-support"))]
            Self::HistoricalFixture => Ok(()),
        }
    }

    pub(crate) fn require_model_profile(
        &self,
        scene: cyder_domain::model::BillingScene,
        profile_id: i64,
    ) -> Result<(), PersistenceError> {
        match self {
            Self::Required(audit)
                if matches!(audit.operation.summary(),
                AuditSummary::Model { billing_changed: true, billing_scene: Some(actual_scene), billing_profile_id: Some(actual_id), .. }
                    if *actual_scene == scene && actual_id.get() == profile_id) =>
            {
                Ok(())
            }
            Self::Required(_) => Err(PersistenceError::ParamInvalid(Some(
                "operation evidence does not match the accounting profile".into(),
            ))),
            #[cfg(any(test, feature = "test-support"))]
            Self::HistoricalFixture => Ok(()),
        }
    }

    pub(crate) fn require_summary(&self, summary: &AuditSummary) -> Result<(), PersistenceError> {
        match self {
            Self::Required(audit) if audit.operation.summary() == summary => Ok(()),
            Self::Required(_) => Err(PersistenceError::ParamInvalid(Some(
                "operation summary does not match the business mutation".into(),
            ))),
            #[cfg(any(test, feature = "test-support"))]
            Self::HistoricalFixture => Ok(()),
        }
    }
}

pub(crate) fn audit_persistence_error(error: OperationAuditRepositoryError) -> PersistenceError {
    match error {
        OperationAuditRepositoryError::Persistence(error) => error,
        _ => PersistenceError::InternalServerError(Some("operation audit append failed".into())),
    }
}

macro_rules! append_mutation_audit {
    ($connection:expr, $audit:expr) => {
        match &$audit {
            $crate::operation_audit::mutation::MutationAudit::Required(audit) => {
                $crate::operation_audit::append_in_transaction(
                    $connection,
                    audit.operation(),
                    audit.stage(),
                )
                .await
                .map_err($crate::operation_audit::mutation::audit_persistence_error)?;
            }
            #[cfg(any(test, feature = "test-support"))]
            $crate::operation_audit::mutation::MutationAudit::HistoricalFixture => {}
        }
    };
}

pub(crate) use append_mutation_audit;
