use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TerminalPersistOutcome {
    Committed {
        commit: cyder_database::terminal::TerminalCommit,
        already_persisted: bool,
    },
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TerminalPersistenceError {
    pub(super) category: EvidenceErrorCategory,
    pub(super) transient: bool,
}

impl TerminalPersistenceError {
    const fn category(self) -> EvidenceErrorCategory {
        self.category
    }

    const fn is_transient(self) -> bool {
        self.transient
    }

    fn from_store(error: cyder_database::terminal::TerminalStoreError) -> Self {
        use cyder_database::terminal::TerminalStoreError as E;
        match error {
            E::Persistence(error) => Self::from_persistence(error),
            E::Database(error) => Self::from_persistence(error.into()),
            E::Evidence(_) | E::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            E::Pricing(cyder_domain::cost::rating::request::RequestPricingError::Context(_)) => {
                Self {
                    category: EvidenceErrorCategory::Validation,
                    transient: false,
                }
            }
            _ => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }
    fn from_persistence(error: cyder_database::error::PersistenceError) -> Self {
        use cyder_database::error::PersistenceError;
        match error {
            PersistenceError::QueueFull { .. } => Self {
                category: EvidenceErrorCategory::RuntimeQueueFull,
                transient: true,
            },
            PersistenceError::AcquireTimeout { .. } => Self {
                category: EvidenceErrorCategory::AcquireTimeout,
                transient: true,
            },
            PersistenceError::PoolAcquire { .. } => Self {
                category: EvidenceErrorCategory::PoolAcquire,
                transient: true,
            },
            PersistenceError::OperationDeadlineExceeded { .. } => Self {
                category: EvidenceErrorCategory::OperationDeadline,
                transient: true,
            },
            PersistenceError::ResultChannelClosed => Self {
                category: EvidenceErrorCategory::ResultChannelClosed,
                transient: true,
            },
            PersistenceError::Execution { .. } | PersistenceError::ReadinessUnavailable { .. } => {
                Self {
                    category: EvidenceErrorCategory::Execution,
                    transient: true,
                }
            }
            PersistenceError::ShuttingDown => Self {
                category: EvidenceErrorCategory::Shutdown,
                transient: false,
            },
            // A concurrent SQLite writer is a bounded wait, not a lost fact.
            PersistenceError::SqliteBusy(_) => Self {
                category: EvidenceErrorCategory::SqliteBusy,
                transient: true,
            },
            PersistenceError::ParamInvalid(_)
            | PersistenceError::DatabaseFatal(_)
            | PersistenceError::DatabaseDup(_)
            | PersistenceError::NotFound(_)
            | PersistenceError::ApiKeySecretUnavailable
            | PersistenceError::InternalServerError(_)
            | PersistenceError::NestedOperation
            // This error is scoped to statistics; reaching Evidence is an invariant failure.
            | PersistenceError::StatisticsBatchBudgetExceeded => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }
}

#[async_trait::async_trait]
pub(super) trait EvidencePersister: Send + Sync {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
        stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError>;
}

pub(super) struct RepositoryEvidencePersister {
    pub(super) database: Arc<DatabaseRuntime>,
    pub(super) performance: Option<Arc<crate::service::performance_log::PerformanceLog>>,
}

#[async_trait::async_trait]
impl EvidencePersister for RepositoryEvidencePersister {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
        stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        use crate::service::performance_log::{EventKind, Operation, Outcome, trace::TraceSpan};
        let mut trace = self.performance.as_ref().map(|logger| {
            TraceSpan::new(
                logger,
                &self.database,
                Operation::TerminalPersistence,
                EventKind::Background,
                uuid::Uuid::parse_str(input.terminal().input().record.request_id.as_str()).ok(),
            )
        });
        let future = self.persist_inner(input);
        let result = if let Some(trace) = &trace {
            trace.run(future).await
        } else {
            future.await
        };
        if let Some(trace) = &mut trace {
            trace.finish_with_stages(
                match &result {
                    Ok(TerminalPersistOutcome::Conflict) => Outcome::Rejected,
                    Ok(_) => Outcome::Success,
                    Err(error)
                        if error.category == EvidenceErrorCategory::OperationDeadline
                            || error.category == EvidenceErrorCategory::AcquireTimeout =>
                    {
                        Outcome::Timeout
                    }
                    Err(error) if error.category == EvidenceErrorCategory::RuntimeQueueFull => {
                        Outcome::Busy
                    }
                    Err(_) => Outcome::Failure,
                },
                stages,
            );
        }
        result
    }
}

impl RepositoryEvidencePersister {
    async fn persist_inner(
        &self,
        input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        use cyder_database::terminal::{
            TerminalPersistOutcome as StoredPersistOutcome, TerminalStore, TerminalStoreError,
        };
        match TerminalStore::persist(self.database.as_ref(), input.clone()).await {
            Ok(StoredPersistOutcome::Inserted(commit)) => Ok(TerminalPersistOutcome::Committed {
                commit,
                already_persisted: false,
            }),
            Ok(StoredPersistOutcome::Existing(commit)) => Ok(TerminalPersistOutcome::Committed {
                commit,
                already_persisted: true,
            }),
            Err(TerminalStoreError::IdempotencyConflict) => Ok(TerminalPersistOutcome::Conflict),
            Err(error) => Err(TerminalPersistenceError::from_store(error)),
        }
    }
}

#[async_trait::async_trait]
pub(super) trait RetrySleeper: Send + Sync {
    async fn sleep(&self, delay: Duration);
}

pub(super) struct TokioRetrySleeper;

#[async_trait::async_trait]
impl RetrySleeper for TokioRetrySleeper {
    async fn sleep(&self, delay: Duration) {
        tokio::time::sleep(delay).await;
    }
}

pub(super) async fn process_submission(
    persister: &dyn EvidencePersister,
    sleeper: &dyn RetrySleeper,
    mut submission: BufferedSubmission,
) {
    let input = submission.take_input();
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_string();
    let config = submission.shared.config.clone();
    let mut attempt_count = 1_u32;
    let mut transient_categories = BTreeSet::new();
    let mut stages = std::mem::take(&mut submission.resources.timings);

    loop {
        crate::debug_event!(
            "persistence.request_record_attempt",
            request_id = &request_id,
            attempt = attempt_count,
        );
        let attempt = AssertUnwindSafe(persister.persist(&input, &stages))
            .catch_unwind()
            .await;
        stages.clear();
        let result = match attempt {
            Ok(result) => result,
            Err(_) => {
                submission.complete(
                    EvidenceSubmissionOutcome::Gap(EvidenceGapReason::WorkerPanicked),
                    attempt_count,
                    Some(EvidenceErrorCategory::Invariant),
                );
                crate::error_event!(
                    "persistence.request_record_attempt_panicked",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                return;
            }
        };

        match result {
            Ok(TerminalPersistOutcome::Committed {
                commit,
                already_persisted,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                // The DB result owns the receipt and sequence barrier; no observer runs after it.
                let _ = commit;
                submission.complete(
                    if already_persisted {
                        EvidenceSubmissionOutcome::AlreadyPersisted
                    } else {
                        EvidenceSubmissionOutcome::Inserted
                    },
                    attempt_count,
                    None,
                );
                return;
            }
            Ok(TerminalPersistOutcome::Conflict) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                let reason = EvidenceGapReason::ConflictingTerminal;
                submission.complete(
                    EvidenceSubmissionOutcome::Conflict(reason),
                    attempt_count,
                    None,
                );
                crate::warn_event!(
                    "persistence.request_record_conflict",
                    request_id = &request_id,
                    reason = reason.as_str(),
                );
                return;
            }
            Err(error) if error.is_transient() && attempt_count < config.max_persist_attempts => {
                let category = error.category();
                transient_categories.insert(category);
                let delay = retry_delay(
                    &config,
                    &input.terminal().input().record.request_id,
                    attempt_count,
                );
                submission.shared.record_retry_scheduled(
                    submission.sequence,
                    category,
                    attempt_count,
                    delay,
                );
                sleeper.sleep(delay).await;
                attempt_count += 1;
            }
            Err(error) => {
                let category = error.category();
                let transient = error.is_transient();
                submission
                    .shared
                    .record_persistence_terminal_failure(transient);
                let reason = if transient {
                    EvidenceGapReason::RetryExhausted
                } else {
                    EvidenceGapReason::PermanentPersistenceError
                };
                submission.complete(
                    EvidenceSubmissionOutcome::Gap(reason),
                    attempt_count,
                    Some(category),
                );
                return;
            }
        }
    }
}

pub(super) fn record_recoveries(
    shared: &WriterShared,
    categories: &BTreeSet<EvidenceErrorCategory>,
    attempt_count: u32,
) {
    for category in categories {
        shared.record_recovery(*category, attempt_count);
    }
}

pub(super) fn retry_delay(
    config: &EvidenceWriterConfig,
    request_id: &RequestRecordId,
    failed_attempt: u32,
) -> Duration {
    let shift = failed_attempt.saturating_sub(1).min(63);
    let exponential = config
        .retry_initial_backoff_ms
        .saturating_mul(1_u64 << shift)
        .min(config.retry_max_backoff_ms);
    let jitter_span = exponential / 5;
    let floor = exponential.saturating_sub(jitter_span);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in request_id
        .as_str()
        .bytes()
        .chain(failed_attempt.to_le_bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let jitter = if jitter_span == 0 {
        0
    } else {
        hash % (jitter_span + 1)
    };
    Duration::from_millis(floor.saturating_add(jitter))
}
