use super::OperationAuditService;
use crate::logging::{StructuredEventLevel, log_structured_event};
use cyder_database::operation_audit::OperationRecordRepository;
use cyder_domain::operation_audit::records::{OperationRecord, RecordError};

impl OperationAuditService {
    /// Call once after the authorized business result is known and its
    /// transaction has ended. This API cannot change or retry that result.
    /// A no-op produces no record. The builder keeps invalid record content
    /// from escaping through a caller's `?` into the business response.
    pub(crate) async fn record_result(
        &self,
        build: impl FnOnce() -> Result<Option<OperationRecord>, RecordError> + Send,
    ) {
        let record = match build() {
            Ok(Some(record)) => record,
            Ok(None) => return,
            Err(_) => {
                warn_failure("CONSTRUCTION");
                return;
            }
        };
        #[cfg(not(test))]
        let result = OperationRecordRepository::insert(&self.database, record).await;
        #[cfg(test)]
        let result = OperationRecordRepository::insert_with_test_fault(
            &self.database,
            record,
            self.record_write_fault,
        )
        .await;
        if let Err(error) = result {
            warn_failure(error.code());
        }
    }
}

fn warn_failure(reason: &'static str) {
    // Never render DTOs, record JSON, domain errors or database error messages.
    log_structured_event(
        StructuredEventLevel::Warning,
        "operation_record.write_failed",
        &[("reason_code", Some(reason.to_owned()))],
    );
}

#[cfg(test)]
mod tests;
