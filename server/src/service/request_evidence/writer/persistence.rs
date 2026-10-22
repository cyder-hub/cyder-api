use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TerminalPersistOutcome {
    #[cfg(test)]
    Inserted {
        request_record_id: i64,
        credit_account: Option<CreditAccountSnapshot>,
        user_account: Option<UserAccountSnapshot>,
    },
    NativeCommitted {
        commit: cyder_database::terminal_v22::TerminalCommitV22,
        already_persisted: bool,
    },
    #[cfg(test)]
    AlreadyPersisted,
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

    #[cfg(test)]
    fn from_store(error: TerminalStoreV17Error) -> Self {
        match error {
            TerminalStoreV17Error::Persistence(error) => Self::from_persistence(error),
            TerminalStoreV17Error::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            TerminalStoreV17Error::IdempotencyConflict
            | TerminalStoreV17Error::InconsistentGraph
            | TerminalStoreV17Error::CreditConflict => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }

    #[cfg(test)]
    fn from_store_v18(error: TerminalStoreV18Error) -> Self {
        match error {
            TerminalStoreV18Error::Persistence(error) => Self::from_persistence(error),
            TerminalStoreV18Error::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            TerminalStoreV18Error::IdempotencyConflict
            | TerminalStoreV18Error::InconsistentGraph
            | TerminalStoreV18Error::CreditConflict => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }

    #[cfg(test)]
    fn from_store_v19(error: TerminalStoreV19Error) -> Self {
        match error {
            TerminalStoreV19Error::Persistence(error) => Self::from_persistence(error),
            TerminalStoreV19Error::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            TerminalStoreV19Error::IdempotencyConflict
            | TerminalStoreV19Error::InconsistentGraph
            | TerminalStoreV19Error::CreditConflict => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }

    #[cfg(test)]
    fn from_store_v20(error: TerminalStoreV20Error) -> Self {
        match error {
            TerminalStoreV20Error::Persistence(error) => Self::from_persistence(error),
            TerminalStoreV20Error::Graph(error) => Self::from_store_v19(error),
            TerminalStoreV20Error::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            TerminalStoreV20Error::OwnerMismatch | TerminalStoreV20Error::IdempotencyConflict => {
                Self {
                    category: EvidenceErrorCategory::Invariant,
                    transient: false,
                }
            }
        }
    }

    #[cfg(test)]
    fn from_store_v21(error: TerminalStoreV21Error) -> Self {
        match error {
            TerminalStoreV21Error::Persistence(error) => Self::from_persistence(error),
            TerminalStoreV21Error::HistoricalShared(error) => Self::from_store_v19(error),
            TerminalStoreV21Error::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            TerminalStoreV21Error::OwnerMismatch
            | TerminalStoreV21Error::IdempotencyConflict
            | TerminalStoreV21Error::InconsistentGraph
            | TerminalStoreV21Error::CreditConflict => Self {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            },
        }
    }
    fn from_store_v22(error: cyder_database::terminal_v22::TerminalStoreV22Error) -> Self {
        use cyder_database::terminal_v22::TerminalStoreV22Error as E;
        match error {
            E::Persistence(error) => Self::from_persistence(error),
            E::Database(error) => Self::from_persistence(error.into()),
            E::Evidence(_) | E::InvalidInput => Self {
                category: EvidenceErrorCategory::Validation,
                transient: false,
            },
            E::Pricing(cyder_domain::cost::rating::v22::PricingV22Error::InvalidContext(_)) => {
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
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        use crate::service::performance_log::{EventKind, Operation, Outcome, trace::TraceSpan};
        let mut trace = self.performance.as_ref().map(|logger| {
            TraceSpan::new(
                logger,
                &self.database,
                Operation::TerminalPersistence,
                EventKind::Background,
                uuid::Uuid::parse_str(input.request_id().as_str()).ok(),
            )
        });
        let future = self.persist_inner(input);
        let result = if let Some(trace) = &trace {
            trace.run(future).await
        } else {
            future.await
        };
        if let Some(trace) = &mut trace {
            trace.finish(match &result {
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
            });
        }
        result
    }
}

impl RepositoryEvidencePersister {
    async fn persist_inner(
        &self,
        input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        match input {
            TerminalRequestInput::V22(value) => {
                use cyder_database::terminal_v22::{
                    TerminalPersistOutcomeV22, TerminalStoreV22, TerminalStoreV22Error,
                };
                match TerminalStoreV22::persist(self.database.as_ref(), (**value).clone()).await {
                    Ok(TerminalPersistOutcomeV22::Inserted(commit)) => {
                        Ok(TerminalPersistOutcome::NativeCommitted {
                            commit,
                            already_persisted: false,
                        })
                    }
                    Ok(TerminalPersistOutcomeV22::Existing(commit)) => {
                        Ok(TerminalPersistOutcome::NativeCommitted {
                            commit,
                            already_persisted: true,
                        })
                    }
                    Err(TerminalStoreV22Error::IdempotencyConflict) => {
                        Ok(TerminalPersistOutcome::Conflict)
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store_v22(error)),
                }
            }
            #[cfg(test)]
            _ => self.persist_historical(input).await,
        }
    }

    #[cfg(test)]
    async fn persist_historical(
        &self,
        input: &TerminalRequestInput,
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        let outcome = match input {
            #[cfg(test)]
            TerminalRequestInput::V17(value) => {
                match TerminalStoreV17::persist(self.database.as_ref(), value.clone()).await {
                    Ok(cyder_database::terminal_v17::TerminalPersistOutcomeV17::Inserted) => {
                        Ok(true)
                    }
                    Ok(cyder_database::terminal_v17::TerminalPersistOutcomeV17::Existing) => {
                        Ok(false)
                    }
                    Err(TerminalStoreV17Error::IdempotencyConflict) => {
                        return Ok(TerminalPersistOutcome::Conflict);
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store(error)),
                }
            }
            #[cfg(test)]
            TerminalRequestInput::V18(value) => {
                match TerminalStoreV18::persist(self.database.as_ref(), value.clone()).await {
                    Ok(cyder_database::terminal_v18::TerminalPersistOutcomeV18::Inserted) => {
                        Ok(true)
                    }
                    Ok(cyder_database::terminal_v18::TerminalPersistOutcomeV18::Existing) => {
                        Ok(false)
                    }
                    Err(TerminalStoreV18Error::IdempotencyConflict) => {
                        return Ok(TerminalPersistOutcome::Conflict);
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store_v18(error)),
                }
            }
            #[cfg(test)]
            TerminalRequestInput::V19(value) => {
                match TerminalStoreV19::persist(self.database.as_ref(), value.clone()).await {
                    Ok(cyder_database::terminal_v19::TerminalPersistOutcomeV19::Inserted) => {
                        Ok(true)
                    }
                    Ok(cyder_database::terminal_v19::TerminalPersistOutcomeV19::Existing) => {
                        Ok(false)
                    }
                    Err(TerminalStoreV19Error::IdempotencyConflict) => {
                        return Ok(TerminalPersistOutcome::Conflict);
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store_v19(error)),
                }
            }
            #[cfg(test)]
            TerminalRequestInput::V20(value) => {
                match TerminalStoreV20::persist(self.database.as_ref(), value.clone()).await {
                    Ok(cyder_database::terminal_v20::TerminalPersistOutcomeV20::Inserted) => {
                        Ok(true)
                    }
                    Ok(cyder_database::terminal_v20::TerminalPersistOutcomeV20::Existing) => {
                        Ok(false)
                    }
                    Err(TerminalStoreV20Error::IdempotencyConflict) => {
                        return Ok(TerminalPersistOutcome::Conflict);
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store_v20(error)),
                }
            }
            TerminalRequestInput::V22(_) => unreachable!("native input dispatched separately"),
            TerminalRequestInput::V21(value) => {
                match TerminalStoreV21::persist(self.database.as_ref(), value.clone()).await {
                    Ok(cyder_database::terminal_v21::TerminalPersistOutcomeV21::Inserted) => {
                        Ok(true)
                    }
                    Ok(cyder_database::terminal_v21::TerminalPersistOutcomeV21::Existing) => {
                        Ok(false)
                    }
                    Err(TerminalStoreV21Error::IdempotencyConflict) => {
                        return Ok(TerminalPersistOutcome::Conflict);
                    }
                    Err(error) => Err(TerminalPersistenceError::from_store_v21(error)),
                }
            }
        };
        match outcome {
            Ok(true) => {
                if let Some(user_id) = input.user_id() {
                    let user_account =
                        UserRepository::get_retiring_source28(self.database.as_ref(), user_id)
                            .await
                            .map_err(|_| TerminalPersistenceError {
                                category: EvidenceErrorCategory::Invariant,
                                transient: false,
                            })?;
                    return Ok(TerminalPersistOutcome::Inserted {
                        request_record_id: input.record_id(),
                        credit_account: None,
                        user_account: Some(user_account),
                    });
                }
                #[cfg(test)]
                let credit_account = match input
                    .request_record()
                    .and_then(|record| record.execution.as_ref())
                    .and_then(|execution| execution.credit.as_ref())
                {
                    Some(credit) => cyder_database::credit_account::CreditAccountRepository::load(
                        self.database.as_ref(),
                        credit.credit_account_id,
                    )
                    .await
                    .map_err(|_| TerminalPersistenceError {
                        category: EvidenceErrorCategory::Invariant,
                        transient: false,
                    })?,
                    None => None,
                };
                #[cfg(test)]
                Ok(TerminalPersistOutcome::Inserted {
                    request_record_id: input.record_id(),
                    credit_account,
                    user_account: None,
                })
            }
            Ok(false) => Ok(TerminalPersistOutcome::AlreadyPersisted),
            Err(error) => Err(error),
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
    notification_sender: &mpsc::Sender<PostCommitNotification>,
) {
    let input = submission.take_input();
    let request_id = input.request_id().as_str().to_string();
    let config = submission.shared.config.clone();
    let mut attempt_count = 1_u32;
    let mut transient_categories = BTreeSet::new();

    loop {
        crate::debug_event!(
            "persistence.request_record_attempt",
            request_id = &request_id,
            attempt = attempt_count,
        );
        let attempt = AssertUnwindSafe(persister.persist(&input))
            .catch_unwind()
            .await;
        let result = match attempt {
            Ok(result) => result,
            Err(_) => {
                if let Some(lease) = submission.take_credit_lease() {
                    lease.release().await;
                }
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
            Ok(TerminalPersistOutcome::NativeCommitted {
                commit,
                already_persisted,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                let credit_lease = submission.take_credit_lease();
                let context = RequestRecordPersistedContext {
                    request_record_id: commit.record_id,
                    request_id: commit.request_id,
                    api_key_id: input.api_key_id(),
                    completed_at: input
                        .received_at()
                        .saturating_add(input.total_duration_ms()),
                    #[cfg(test)]
                    credit_account: None,
                    #[cfg(test)]
                    user_account: None,
                    native_wallet: commit.wallet,
                    #[cfg(test)]
                    final_error_stage: None,
                    #[cfg(test)]
                    response_visibility: cyder_domain::enums::ResponseVisibility::Unknown,
                };
                dispatch_post_commit_notification(
                    notification_sender,
                    submission,
                    attempt_count,
                    context,
                    credit_lease,
                    already_persisted,
                )
                .await;
                return;
            }
            #[cfg(test)]
            Ok(TerminalPersistOutcome::Inserted {
                request_record_id,
                credit_account,
                user_account,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                let credit_lease = submission.take_credit_lease();
                let context = RequestRecordPersistedContext {
                    request_record_id,
                    request_id: request_id.clone(),
                    api_key_id: input.api_key_id(),
                    completed_at: input
                        .received_at()
                        .saturating_add(input.total_duration_ms()),
                    credit_account,
                    user_account,
                    native_wallet: None,
                    #[cfg(test)]
                    final_error_stage: None,
                    #[cfg(test)]
                    response_visibility: cyder_domain::enums::ResponseVisibility::Unknown,
                };
                crate::debug_event!(
                    "persistence.request_record_inserted",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                dispatch_post_commit_notification(
                    notification_sender,
                    submission,
                    attempt_count,
                    context,
                    credit_lease,
                    false,
                )
                .await;
                return;
            }
            #[cfg(test)]
            Ok(TerminalPersistOutcome::AlreadyPersisted) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                if let Some(lease) = submission.take_credit_lease() {
                    lease.release().await;
                }
                submission.complete(
                    EvidenceSubmissionOutcome::AlreadyPersisted,
                    attempt_count,
                    None,
                );
                crate::debug_event!(
                    "persistence.request_record_already_persisted",
                    request_id = &request_id,
                    attempt = attempt_count,
                );
                return;
            }
            Ok(TerminalPersistOutcome::Conflict) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                if let Some(lease) = submission.take_credit_lease() {
                    lease.release().await;
                }
                let reason = EvidenceGapReason::ConflictingTerminal;
                submission.complete(
                    EvidenceSubmissionOutcome::Conflict(reason),
                    attempt_count,
                    None,
                );
                crate::warn_event!(
                    "persistence.request_record_conflict",
                    request_id = &request_id,
                    schema_version = input.schema_version(),
                    reason = reason.as_str(),
                );
                return;
            }
            Err(error) if error.is_transient() && attempt_count < config.max_persist_attempts => {
                let category = error.category();
                transient_categories.insert(category);
                let delay = retry_delay(&config, input.request_id(), attempt_count);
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
                if let Some(lease) = submission.take_credit_lease() {
                    lease.release().await;
                }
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
