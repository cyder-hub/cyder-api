//! Independent result records and permission-filtered read projections.
use crate::error::PersistenceError;
use cyder_domain::operation_audit::OperationAuditError;
use thiserror::Error;
mod read;
mod records;
pub use read::{
    OperationAssociation, OperationAuditActorOption, OperationAuditCursor, OperationAuditDetail,
    OperationAuditDetailRecord, OperationAuditFilters, OperationAuditItem, OperationAuditOptions,
    OperationAuditPage, OperationAuditTargetOption,
};
#[cfg(any(test, feature = "test-support"))]
pub use records::OperationRecordWriteFault;
pub use records::{OperationRecordRepository, OperationRecordWriteError};
#[derive(Debug, Error)]
pub enum OperationAuditRepositoryError {
    #[error("stored operation record violates its contract")]
    InvalidStoredEvidence,
    #[error(transparent)]
    Domain(#[from] OperationAuditError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}
impl From<diesel::result::Error> for OperationAuditRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}
pub struct OperationAuditRepository;
