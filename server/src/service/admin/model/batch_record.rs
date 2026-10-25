use super::*;
use futures::FutureExt;
use std::{panic::AssertUnwindSafe, sync::Mutex};
use tokio_util::sync::CancellationToken;

struct CapturedBatchItem {
    value: Result<BatchItem, RecordError>,
    captured: bool,
}
#[derive(Clone)]
pub(super) struct BatchRecording {
    cancellation: CancellationToken,
    items: Arc<Mutex<Vec<CapturedBatchItem>>>,
}
impl BatchRecording {
    fn new(targets: Vec<(Option<i64>, Option<String>)>) -> Self {
        Self {
            cancellation: CancellationToken::new(),
            items: Arc::new(Mutex::new(
                targets
                    .into_iter()
                    .map(|(id, name)| CapturedBatchItem {
                        captured: false,
                        value: (|| {
                            Ok(BatchItem {
                                target: RecordTarget {
                                    kind: TargetKind::PhysicalModel,
                                    id: id.map(EntityId::new).transpose()?,
                                },
                                unresolved_public_name: name.filter(|name| {
                                    !name.is_empty() && !name.chars().any(char::is_control)
                                }),
                                outcome: BatchItemOutcome::Unknown {
                                    reason: UnknownReason::CompletionLost,
                                    known_changes: None,
                                },
                            })
                        })(),
                    })
                    .collect(),
            )),
        }
    }
    pub(super) fn cancelled_from(&self, index: usize) -> bool {
        if !self.cancellation.is_cancelled() {
            return false;
        }
        for item in self.items.lock().unwrap().iter_mut().skip(index) {
            if let Ok(value) = &mut item.value {
                item.captured = true;
                value.outcome = BatchItemOutcome::Failed {
                    reason: FailureReason::CancelledBeforeExecution,
                };
            }
        }
        true
    }
    pub(super) fn applied(
        &self,
        index: usize,
        id: i64,
        build: impl FnOnce() -> Result<Changes, RecordError>,
    ) {
        let result = EntityId::new(id).and_then(|id| {
            build().map(|changes| BatchItem {
                target: RecordTarget {
                    kind: TargetKind::PhysicalModel,
                    id: Some(id),
                },
                unresolved_public_name: None,
                outcome: BatchItemOutcome::Applied {
                    changes,
                    post_commit_failure: None,
                },
            })
        });
        self.items.lock().unwrap()[index] = CapturedBatchItem {
            value: result,
            captured: true,
        };
    }
    pub(super) fn noop(&self, index: usize, id: i64) {
        self.items.lock().unwrap()[index] = CapturedBatchItem {
            captured: true,
            value: EntityId::new(id).map(|id| BatchItem {
                target: RecordTarget {
                    kind: TargetKind::PhysicalModel,
                    id: Some(id),
                },
                unresolved_public_name: None,
                outcome: BatchItemOutcome::Noop,
            }),
        };
    }
    pub(super) fn fail(&self, index: usize, failure: ResultFailure) {
        let mut items = self.items.lock().unwrap();
        let entry = &mut items[index];
        let Ok(item) = &mut entry.value else {
            return;
        };
        if entry.captured && !matches!(item.outcome, BatchItemOutcome::Applied { .. }) {
            return;
        }
        entry.captured = true;
        match &mut item.outcome {
            BatchItemOutcome::Applied {
                post_commit_failure,
                ..
            } => {
                *post_commit_failure = Some(match failure {
                    ResultFailure::PostCommit(reason) => reason,
                    _ => PostCommitFailure::ResultReadFailed,
                });
            }
            BatchItemOutcome::Unknown {
                reason: UnknownReason::CompletionLost,
                ..
            } => {
                item.outcome = match failure {
                    ResultFailure::Failed(reason) => BatchItemOutcome::Failed { reason },
                    ResultFailure::Unknown(reason) => BatchItemOutcome::Unknown {
                        reason,
                        known_changes: None,
                    },
                    ResultFailure::PostCommit(_) => BatchItemOutcome::Unknown {
                        reason: UnknownReason::ResultUnavailable,
                        known_changes: None,
                    },
                };
            }
            _ => {}
        }
    }
}
impl ModelAdminService {
    pub(super) async fn recorded_batch<T, F, Fut>(
        &self,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target: Option<i64>,
        targets: Vec<(Option<i64>, Option<String>)>,
        operation: F,
    ) -> Result<T, ModelCommandError>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ModelCommandError>> + Send + 'static,
    {
        let record = ResultRecord::new(
            self.mutation_runner.operation_records(),
            actor,
            kind,
            target,
        );
        let recording = BatchRecording::new(targets);
        let guard = recording.cancellation.clone().drop_guard();
        let mut service = self.clone();
        service.batch_record = Some(recording.clone());
        let result = tokio::spawn(async move {
            let result = AssertUnwindSafe(operation(service))
                .catch_unwind()
                .await
                .unwrap_or(Err(ModelCommandError::CompletionLost));
            let items = std::mem::take(&mut *recording.items.lock().unwrap())
                .into_iter()
                .map(|item| item.value)
                .collect();
            record.finish_batch(items).await;
            result
        })
        .await
        .map_err(|_| ModelCommandError::CompletionLost)?;
        guard.disarm();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn captured_unknown_cause_is_not_replaced_by_a_later_generic_response_reason() {
        let recording = BatchRecording::new(vec![(Some(1), None)]);
        recording.fail(0, ResultFailure::Unknown(UnknownReason::CompletionLost));
        recording.fail(0, ResultFailure::Unknown(UnknownReason::ResultUnavailable));
        let items = recording.items.lock().unwrap();
        assert!(matches!(
            &items[0].value,
            Ok(BatchItem {
                outcome: BatchItemOutcome::Unknown {
                    reason: UnknownReason::CompletionLost,
                    ..
                },
                ..
            })
        ));
    }
}
