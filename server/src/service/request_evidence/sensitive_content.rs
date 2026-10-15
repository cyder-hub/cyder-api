//! Payload-free request evaluation. The Evidence terminal latch seals it once;
//! neither the finalizer nor Writer retains a policy snapshot or restore map.
use cyder_domain::{
    enums::{RequestOperation, RequestRecordStatus},
    request_evidence::RequestRecordId,
    sensitive_content::{
        EvaluationStatus, SensitiveContentSummaryInputV1, SensitiveContentSummaryV1, SummaryError,
        presets::CATALOG_VERSION, summary::SUMMARY_SCHEMA_VERSION,
    },
};
use std::sync::Mutex;

pub(crate) struct SensitiveEvaluation {
    state: Mutex<EvaluationState>,
}
struct EvaluationState {
    input: SensitiveContentSummaryInputV1,
    sealed: bool,
}
impl std::fmt::Debug for SensitiveEvaluation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SensitiveEvaluation")
            .finish_non_exhaustive()
    }
}
impl SensitiveEvaluation {
    pub(crate) fn new(
        request_id: RequestRecordId,
        user_id: i64,
        operation: RequestOperation,
    ) -> Self {
        Self {
            state: Mutex::new(EvaluationState {
                sealed: false,
                input: SensitiveContentSummaryInputV1 {
                    schema_version: SUMMARY_SCHEMA_VERSION,
                    request_id,
                    user_id,
                    provider_id: None,
                    policy_revision: None,
                    catalog_version: CATALOG_VERSION,
                    status: if operation == RequestOperation::Conversation {
                        EvaluationStatus::NotEvaluated
                    } else {
                        EvaluationStatus::NotApplicable
                    },
                    candidates: 0,
                    replacements: 0,
                    mappings: 0,
                    restorations: 0,
                    failure_reason: None,
                    rules: Vec::new(),
                },
            }),
        }
    }
    pub(crate) fn read<T>(
        &self,
        read: impl FnOnce(&SensitiveContentSummaryInputV1) -> T,
    ) -> Result<T, ()> {
        let state = self.state.lock().map_err(|_| ())?;
        Ok(read(&state.input))
    }
    pub(crate) fn update<T>(
        &self,
        update: impl FnOnce(&mut SensitiveContentSummaryInputV1) -> T,
    ) -> Result<T, ()> {
        let mut state = self.state.lock().map_err(|_| ())?;
        if state.sealed {
            return Err(());
        }
        Ok(update(&mut state.input))
    }
    pub(crate) fn seal(
        &self,
        status: RequestRecordStatus,
        provider_id: Option<i64>,
    ) -> Result<Option<SensitiveContentSummaryV1>, SummaryError> {
        let mut state = self.state.lock().map_err(|_| SummaryError::Inconsistent)?;
        if state.sealed {
            return Err(SummaryError::Inconsistent);
        }
        state.sealed = true;
        if state
            .input
            .provider_id
            .is_some_and(|id| Some(id) != provider_id)
        {
            return Err(SummaryError::Inconsistent);
        }
        state.input.provider_id = provider_id;
        if status == RequestRecordStatus::Cancelled
            && matches!(
                state.input.status,
                EvaluationStatus::Evaluated | EvaluationStatus::NotEvaluated
            )
        {
            state.input.status = EvaluationStatus::Cancelled;
            state.input.failure_reason = None;
        }
        if state.input.candidates == 0 {
            return Ok(None);
        }
        let summary = SensitiveContentSummaryV1::try_new(state.input.clone())?;
        if !summary.has_rule_hits() {
            return Err(SummaryError::Inconsistent);
        }
        Ok(Some(summary))
    }
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Result<SensitiveContentSummaryInputV1, ()> {
        self.read(Clone::clone)
    }
}

pub(crate) async fn load_summary(
    database: &cyder_database::runtime::DatabaseRuntime,
    request_id: String,
) -> Result<Option<SensitiveContentSummaryV1>, cyder_database::error::PersistenceError> {
    use cyder_database::{
        error::PersistenceError,
        sensitive_content::{SensitiveSummaryRepository, SensitiveSummaryRepositoryError},
    };
    SensitiveSummaryRepository::load_by_request_id(database, request_id)
        .await
        .map_err(|error| match error {
            SensitiveSummaryRepositoryError::Persistence(error) => error,
            SensitiveSummaryRepositoryError::Invalid => PersistenceError::DatabaseFatal(Some(
                "Sensitive content summary validation failed".into(),
            )),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::sensitive_content::{PresetId, RuleAction, RuleId, RuleSummary};
    fn evaluation(operation: RequestOperation) -> SensitiveEvaluation {
        SensitiveEvaluation::new(
            RequestRecordId::parse("00000000-0000-0000-0000-000000001101").unwrap(),
            17,
            operation,
        )
    }
    #[test]
    fn sensitive_content_collector_seals_applicability_and_cancellation_once() {
        let utility = evaluation(RequestOperation::Embedding);
        assert!(
            utility
                .seal(RequestRecordStatus::Cancelled, Some(23))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            utility.snapshot().unwrap().status,
            EvaluationStatus::NotApplicable
        );
        assert_eq!(utility.snapshot().unwrap().provider_id, Some(23));
        assert!(utility.update(|facts| facts.restorations = 1).is_err());
        assert!(
            utility
                .seal(RequestRecordStatus::Success, Some(23))
                .is_err()
        );
        let pending = evaluation(RequestOperation::Conversation);
        assert!(
            pending
                .seal(RequestRecordStatus::Cancelled, None)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            pending.snapshot().unwrap().status,
            EvaluationStatus::Cancelled
        );
        let failed = evaluation(RequestOperation::Conversation);
        failed
            .update(|facts| {
                facts.status = EvaluationStatus::Failed;
                facts.failure_reason = Some(cyder_domain::sensitive_content::FailureReason::Busy);
            })
            .unwrap();
        assert!(
            failed
                .seal(RequestRecordStatus::Cancelled, None)
                .unwrap()
                .is_none()
        );
        assert_eq!(failed.snapshot().unwrap().status, EvaluationStatus::Failed);
    }
    #[test]
    fn sensitive_content_collector_terminal_seal_is_linearized_with_late_restoration_counts() {
        use std::sync::{
            Arc, Barrier,
            atomic::{AtomicU64, Ordering},
        };
        let collector = Arc::new(evaluation(RequestOperation::Conversation));
        collector
            .update(|facts| {
                facts.provider_id = Some(23);
                facts.policy_revision = Some(1);
                facts.status = EvaluationStatus::Evaluated;
                facts.candidates = 1;
                facts.replacements = 1;
                facts.mappings = 1;
                facts.rules = vec![RuleSummary {
                    rule_id: RuleId::Preset(PresetId::AwsAccessKeyId),
                    action: RuleAction::Replace,
                    candidates: 1,
                    replacements: 1,
                }];
            })
            .unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let accepted = Arc::new(AtomicU64::new(0));
        let writer = Arc::clone(&collector);
        let ready = Arc::clone(&barrier);
        let count = Arc::clone(&accepted);
        let job = std::thread::spawn(move || {
            ready.wait();
            for _ in 0..1024 {
                if writer.update(|facts| facts.restorations += 1).is_ok() {
                    count.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        barrier.wait();
        let summary = collector
            .seal(RequestRecordStatus::Cancelled, Some(23))
            .unwrap()
            .unwrap();
        job.join().unwrap();
        assert_eq!(
            summary.input().restorations,
            accepted.load(Ordering::Relaxed)
        );
        assert_eq!(summary.input().status, EvaluationStatus::Cancelled);
        assert_eq!(summary.input().replacements, 1);
        assert!(summary.canonical_payload().unwrap().len() <= 65536);
        assert!(
            collector
                .update(|facts| facts.restorations = u64::MAX)
                .is_err()
        );
    }
}
