use super::*;

#[async_trait::async_trait]
pub(super) trait EvidencePersister: Send + Sync {
    async fn persist(
        &self,
        envelope: &VersionedEvidenceEnvelope,
    ) -> Result<PersistOutcome, EvidencePersistenceError>;
}

pub(super) struct RepositoryEvidencePersister {
    pub(super) database: Arc<DatabaseRuntime>,
}

#[async_trait::async_trait]
impl EvidencePersister for RepositoryEvidencePersister {
    async fn persist(
        &self,
        envelope: &VersionedEvidenceEnvelope,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        RequestRecordRepository::persist_envelope(self.database.as_ref(), envelope).await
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
    let envelope = submission.take_envelope();
    let request_id = envelope.request_id().as_str().to_string();
    let config = submission.shared.config.clone();
    let mut attempt_count = 1_u32;
    let mut transient_categories = BTreeSet::new();

    loop {
        crate::debug_event!(
            "persistence.request_record_attempt",
            request_id = &request_id,
            attempt = attempt_count,
        );
        let attempt = AssertUnwindSafe(persister.persist(&envelope))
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
            Ok(PersistOutcome::Inserted {
                request_record_id,
                credit_account,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                let credit_lease = submission.take_credit_lease();
                let context = RequestRecordPersistedContext {
                    request_record_id,
                    request_id: request_id.clone(),
                    api_key_id: envelope.request_record().api_key.id,
                    completed_at: envelope.request_record().timing.completed_at,
                    credit_account,
                    #[cfg(test)]
                    final_error_stage: (envelope.request_record().outcome.status
                        != cyder_domain::enums::RequestRecordStatus::Success)
                        .then_some(envelope.request_record().outcome.stage),
                    #[cfg(test)]
                    response_visibility: envelope.request_record().outcome.visibility,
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
                )
                .await;
                return;
            }
            Ok(PersistOutcome::AlreadyPersisted { .. }) => {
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
            Ok(PersistOutcome::Conflict {
                existing_request_record_id,
                conflict_kind,
            }) => {
                record_recoveries(&submission.shared, &transient_categories, attempt_count);
                if let Some(lease) = submission.take_credit_lease() {
                    lease.release().await;
                }
                let reason = match conflict_kind {
                    EvidenceConflictKind::ConflictingTerminal => {
                        EvidenceGapReason::ConflictingTerminal
                    }
                    EvidenceConflictKind::RecordWithoutReceipt => {
                        EvidenceGapReason::RecordWithoutReceipt
                    }
                };
                submission.complete(
                    EvidenceSubmissionOutcome::Conflict(reason),
                    attempt_count,
                    None,
                );
                crate::warn_event!(
                    "persistence.request_record_conflict",
                    request_id = &request_id,
                    existing_request_record_id = existing_request_record_id,
                    schema_version = envelope.schema_version(),
                    digest_prefix = &envelope.content_sha256()[..12],
                    reason = reason.as_str(),
                );
                return;
            }
            Err(error) if error.is_transient() && attempt_count < config.max_persist_attempts => {
                let category = error.category();
                transient_categories.insert(category);
                let delay = retry_delay(&config, envelope.request_id(), attempt_count);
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
