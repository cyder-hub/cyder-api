use super::*;

pub(super) struct WriterRuntimeState {
    pub(super) lifecycle: EvidenceWriterLifecycle,
    pub(super) drain_started: bool,
    pub(super) last_assigned_sequence: u64,
    pub(super) completed_sequence: u64,
    pub(super) completed_ranges: BTreeMap<u64, u64>,
    pub(super) flush_barriers: BTreeMap<u64, FlushBarrierState>,
    pub(super) queue_depth: usize,
    pub(super) queue_high_water: usize,
    pub(super) buffered_bytes: usize,
    pub(super) buffered_bytes_high_water: usize,
    pub(super) admission_waiters: usize,
    pub(super) admission_waiters_high_water: usize,
    pub(super) in_flight: usize,
    pub(super) in_flight_high_water: usize,
    pub(super) enqueued: u64,
    pub(super) inserted: u64,
    pub(super) already_persisted: u64,
    pub(super) conflicts: u64,
    pub(super) retry_attempts: u64,
    pub(super) retry_exhausted: u64,
    pub(super) permanent_failures: u64,
    pub(super) gap_total: u64,
    pub(super) gaps_by_reason: BTreeMap<EvidenceGapReason, u64>,
    pub(super) recent_gaps: VecDeque<EvidenceGapSample>,
    pub(super) worker_panics: u64,
    pub(super) notification_pending: usize,
    pub(super) notification_completed: u64,
    pub(super) notification_deferred: u64,
    pub(super) notification_failed: u64,
    pub(super) finalizations_active: usize,
    pub(super) finalizations_high_water: usize,
    pub(super) last_success_at: Option<i64>,
    pub(super) last_error_at: Option<i64>,
    pub(super) last_recovery_at: Option<i64>,
    pub(super) last_flush_report: Option<super::EvidenceFlushReport>,
    pub(super) last_drain_report: Option<super::EvidenceDrainReport>,
}

pub(super) const EVIDENCE_FAILURE_LOG_WINDOW_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FailureLogDecision {
    Emit { occurrences: u64 },
    Suppress,
}

#[derive(Debug)]
pub(super) struct FailureLogWindow {
    started_at: i64,
    suppressed: u64,
}

impl FailureLogWindow {
    fn observe(&mut self, now: i64) -> FailureLogDecision {
        if now.saturating_sub(self.started_at) >= EVIDENCE_FAILURE_LOG_WINDOW_MS {
            let occurrences = self.suppressed.saturating_add(1);
            self.started_at = now;
            self.suppressed = 0;
            FailureLogDecision::Emit { occurrences }
        } else {
            self.suppressed = self.suppressed.saturating_add(1);
            FailureLogDecision::Suppress
        }
    }
}

#[derive(Default)]
pub(super) struct EvidenceLogThrottle {
    gaps: BTreeMap<EvidenceGapReason, FailureLogWindow>,
    persistence: BTreeMap<EvidenceErrorCategory, FailureLogWindow>,
}

impl EvidenceLogThrottle {
    pub(super) fn observe_gap(
        &mut self,
        reason: EvidenceGapReason,
        now: i64,
    ) -> FailureLogDecision {
        match self.gaps.get_mut(&reason) {
            Some(window) => window.observe(now),
            None => {
                self.gaps.insert(
                    reason,
                    FailureLogWindow {
                        started_at: now,
                        suppressed: 0,
                    },
                );
                FailureLogDecision::Emit { occurrences: 1 }
            }
        }
    }

    pub(super) fn observe_persistence_failure(
        &mut self,
        category: EvidenceErrorCategory,
        now: i64,
    ) -> FailureLogDecision {
        match self.persistence.get_mut(&category) {
            Some(window) => window.observe(now),
            None => {
                self.persistence.insert(
                    category,
                    FailureLogWindow {
                        started_at: now,
                        suppressed: 0,
                    },
                );
                FailureLogDecision::Emit { occurrences: 1 }
            }
        }
    }

    pub(super) fn observe_persistence_recovery(
        &mut self,
        category: EvidenceErrorCategory,
    ) -> Option<u64> {
        self.persistence
            .remove(&category)
            .map(|window| window.suppressed)
    }
}

impl Default for WriterRuntimeState {
    fn default() -> Self {
        Self {
            lifecycle: EvidenceWriterLifecycle::Open,
            drain_started: false,
            last_assigned_sequence: 0,
            completed_sequence: 0,
            completed_ranges: BTreeMap::new(),
            flush_barriers: BTreeMap::new(),
            queue_depth: 0,
            queue_high_water: 0,
            buffered_bytes: 0,
            buffered_bytes_high_water: 0,
            admission_waiters: 0,
            admission_waiters_high_water: 0,
            in_flight: 0,
            in_flight_high_water: 0,
            enqueued: 0,
            inserted: 0,
            already_persisted: 0,
            conflicts: 0,
            retry_attempts: 0,
            retry_exhausted: 0,
            permanent_failures: 0,
            gap_total: 0,
            gaps_by_reason: BTreeMap::new(),
            recent_gaps: VecDeque::with_capacity(RECENT_EVIDENCE_GAP_LIMIT),
            worker_panics: 0,
            notification_pending: 0,
            notification_completed: 0,
            notification_deferred: 0,
            notification_failed: 0,
            finalizations_active: 0,
            finalizations_high_water: 0,
            last_success_at: None,
            last_error_at: None,
            last_recovery_at: None,
            last_flush_report: None,
            last_drain_report: None,
        }
    }
}

pub(super) struct WriterShared {
    pub(super) config: EvidenceWriterConfig,
    pub(super) state: Mutex<WriterRuntimeState>,
    pub(super) log_throttle: Mutex<EvidenceLogThrottle>,
    pub(super) changed: tokio::sync::Notify,
    pub(super) persistence_task_reporter: Option<TaskReporter>,
    pub(super) post_commit_task_reporter: Option<TaskReporter>,
}

impl WriterShared {
    pub(super) fn next_sequence(&self) -> SubmissionSequence {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.last_assigned_sequence = state
            .last_assigned_sequence
            .checked_add(1)
            .expect("evidence submission sequence exhausted");
        SubmissionSequence::new(state.last_assigned_sequence)
            .expect("evidence submission sequence must remain non-zero")
    }

    pub(super) fn snapshot(&self) -> EvidenceWriterSnapshot {
        let state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        EvidenceWriterSnapshot {
            lifecycle: state.lifecycle,
            queue_capacity: self.config.queue_capacity,
            queue_depth: state.queue_depth,
            queue_high_water: state.queue_high_water,
            max_buffered_bytes: self.config.max_buffered_bytes,
            buffered_bytes: state.buffered_bytes,
            buffered_bytes_high_water: state.buffered_bytes_high_water,
            admission_waiters: state.admission_waiters,
            admission_waiters_high_water: state.admission_waiters_high_water,
            in_flight: state.in_flight,
            in_flight_high_water: state.in_flight_high_water,
            enqueued: state.enqueued,
            inserted: state.inserted,
            already_persisted: state.already_persisted,
            conflicts: state.conflicts,
            retry_attempts: state.retry_attempts,
            retry_exhausted: state.retry_exhausted,
            permanent_failures: state.permanent_failures,
            gap_total: state.gap_total,
            gaps_by_reason: state.gaps_by_reason.clone(),
            recent_gaps: state.recent_gaps.iter().cloned().collect(),
            notification_pending: state.notification_pending,
            notification_completed: state.notification_completed,
            notification_deferred: state.notification_deferred,
            notification_failed: state.notification_failed,
            finalizations_active: state.finalizations_active,
            finalizations_high_water: state.finalizations_high_water,
            worker_panics: state.worker_panics,
            last_success_at: state.last_success_at,
            last_error_at: state.last_error_at,
            last_recovery_at: state.last_recovery_at,
            last_flush_report: state.last_flush_report.clone(),
            last_drain_report: state.last_drain_report.clone(),
        }
    }

    pub(super) fn lifecycle(&self) -> EvidenceWriterLifecycle {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle
    }

    pub(super) fn transition_to_closed(&self) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle = EvidenceWriterLifecycle::Closed;
        self.changed.notify_waiters();
    }

    pub(super) fn transition_to_failed(&self) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .lifecycle = EvidenceWriterLifecycle::Failed;
        self.changed.notify_waiters();
    }

    pub(super) fn mark_finalization_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.finalizations_active = state.finalizations_active.saturating_add(1);
        state.finalizations_high_water = state
            .finalizations_high_water
            .max(state.finalizations_active);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn mark_finalization_completed(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.finalizations_active = state.finalizations_active.saturating_sub(1);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn finalizations_active(&self) -> usize {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .finalizations_active
    }

    pub(super) fn reserve_bytes(
        self: &Arc<Self>,
        bytes: usize,
    ) -> Result<ByteReservation, EvidenceGapReason> {
        if bytes > self.config.max_buffered_bytes {
            return Err(EvidenceGapReason::EnvelopeExceedsBufferBudget);
        }
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state.lifecycle != EvidenceWriterLifecycle::Open {
            return Err(EvidenceGapReason::WriterNotAccepting);
        }
        let Some(next) = state.buffered_bytes.checked_add(bytes) else {
            return Err(EvidenceGapReason::BufferBudgetExhausted);
        };
        if next > self.config.max_buffered_bytes {
            return Err(EvidenceGapReason::BufferBudgetExhausted);
        }
        state.buffered_bytes = next;
        state.buffered_bytes_high_water = state.buffered_bytes_high_water.max(next);
        drop(state);
        self.changed.notify_waiters();
        Ok(ByteReservation {
            shared: Arc::clone(self),
            bytes,
        })
    }

    pub(super) fn mark_waiter_started(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.admission_waiters += 1;
        state.admission_waiters_high_water = state
            .admission_waiters_high_water
            .max(state.admission_waiters);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn mark_waiter_finished(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.admission_waiters = state.admission_waiters.saturating_sub(1);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn mark_enqueued(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.queue_depth += 1;
        state.queue_high_water = state.queue_high_water.max(state.queue_depth);
        state.enqueued = state.enqueued.saturating_add(1);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn mark_in_flight(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.queue_depth = state.queue_depth.saturating_sub(1);
        state.in_flight += 1;
        state.in_flight_high_water = state.in_flight_high_water.max(state.in_flight);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn complete(
        &self,
        phase: SubmissionPhase,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        outcome: EvidenceSubmissionOutcome,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
        post_commit_notification: bool,
    ) {
        let now = now_ms();
        let mut gap_reason = None;
        let mut task_tick_succeeded = false;
        let mut completes_sequence = !post_commit_notification;
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        match phase {
            SubmissionPhase::Queued => {
                state.queue_depth = state.queue_depth.saturating_sub(1);
            }
            SubmissionPhase::InFlight => {
                state.in_flight = state.in_flight.saturating_sub(1);
            }
        }
        match outcome {
            EvidenceSubmissionOutcome::Inserted => {
                state.inserted = state.inserted.saturating_add(1);
                state.last_success_at = Some(now);
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.inserted = totals.inserted.saturating_add(1);
                });
                completes_sequence = false;
                task_tick_succeeded = true;
            }
            EvidenceSubmissionOutcome::AlreadyPersisted => {
                state.already_persisted = state.already_persisted.saturating_add(1);
                state.last_success_at = Some(now);
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.already_persisted = totals.already_persisted.saturating_add(1);
                });
                task_tick_succeeded = true;
            }
            EvidenceSubmissionOutcome::Conflict(reason) => {
                state.conflicts = state.conflicts.saturating_add(1);
                state.last_error_at = Some(now);
                Self::push_gap(
                    &mut state,
                    sequence,
                    request_id,
                    reason,
                    attempt_count,
                    error_category,
                    now,
                );
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.conflicts = totals.conflicts.saturating_add(1);
                    totals.gaps = totals.gaps.saturating_add(1);
                });
                gap_reason = Some(reason);
            }
            EvidenceSubmissionOutcome::Gap(reason) => {
                state.last_error_at = Some(now);
                Self::push_gap(
                    &mut state,
                    sequence,
                    request_id,
                    reason,
                    attempt_count,
                    error_category,
                    now,
                );
                Self::update_barriers(&mut state, sequence, |totals| {
                    totals.gaps = totals.gaps.saturating_add(1);
                });
                gap_reason = Some(reason);
            }
        }
        drop(state);
        if let Some(reporter) = self.persistence_task_reporter.as_ref() {
            if task_tick_succeeded {
                reporter.tick_succeeded();
            } else {
                reporter.tick_failed();
            }
        }
        if let Some(reason) = gap_reason {
            self.log_gap(reason, now);
        }
        if completes_sequence {
            self.mark_sequence_completed(sequence);
        }
        self.changed.notify_waiters();
    }

    pub(super) fn record_gap(
        &self,
        sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
    ) {
        let now = now_ms();
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.last_error_at = Some(now);
        Self::push_gap(
            &mut state,
            sequence,
            request_id,
            reason,
            attempt_count,
            error_category,
            now,
        );
        Self::update_barriers(&mut state, sequence, |totals| {
            totals.gaps = totals.gaps.saturating_add(1);
        });
        drop(state);
        if let Some(reporter) = self.persistence_task_reporter.as_ref() {
            reporter.tick_failed();
        }
        self.log_gap(reason, now);
        self.mark_sequence_completed(sequence);
        self.changed.notify_waiters();
    }

    pub(super) fn record_retry_scheduled(
        &self,
        sequence: SubmissionSequence,
        category: EvidenceErrorCategory,
        failed_attempt: u32,
        delay: Duration,
    ) {
        let now = now_ms();
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            state.retry_attempts = state.retry_attempts.saturating_add(1);
            state.last_error_at = Some(now);
            Self::update_barriers(&mut state, sequence, |totals| {
                totals.retry_attempts = totals.retry_attempts.saturating_add(1);
            });
        }
        crate::debug_event!(
            "persistence.request_record_retry_scheduled",
            category = category.as_str(),
            failed_attempt = failed_attempt,
            delay_ms = delay.as_millis(),
        );
        let decision = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_persistence_failure(category, now);
        if let FailureLogDecision::Emit { occurrences } = decision {
            crate::warn_event!(
                "persistence.request_record_degraded",
                category = category.as_str(),
                occurrences = occurrences,
            );
        }
        self.changed.notify_waiters();
    }

    pub(super) fn record_persistence_terminal_failure(&self, transient: bool) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if transient {
            state.retry_exhausted = state.retry_exhausted.saturating_add(1);
        } else {
            state.permanent_failures = state.permanent_failures.saturating_add(1);
        }
    }

    pub(super) fn record_recovery(&self, category: EvidenceErrorCategory, attempt_count: u32) {
        let now = now_ms();
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .last_recovery_at = Some(now);
        if let Some(suppressed) = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_persistence_recovery(category)
        {
            crate::info_event!(
                "persistence.request_evidence_recovered",
                category = category.as_str(),
                recovery_attempt_count = attempt_count,
                suppressed = suppressed,
            );
        }
        self.changed.notify_waiters();
    }

    pub(super) fn mark_notification_pending(&self) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        state.notification_pending = state.notification_pending.saturating_add(1);
        drop(state);
        self.changed.notify_waiters();
    }

    pub(super) fn complete_notification(
        &self,
        sequence: SubmissionSequence,
        outcome: NotificationOutcome,
        was_pending: bool,
    ) {
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            if was_pending {
                state.notification_pending = state.notification_pending.saturating_sub(1);
            }
            match outcome {
                NotificationOutcome::Completed => {
                    state.notification_completed = state.notification_completed.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_completed =
                            totals.notification_completed.saturating_add(1);
                    });
                }
                NotificationOutcome::Deferred => {
                    state.notification_deferred = state.notification_deferred.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_deferred =
                            totals.notification_deferred.saturating_add(1);
                    });
                }
                NotificationOutcome::Failed => {
                    state.notification_failed = state.notification_failed.saturating_add(1);
                    Self::update_barriers(&mut state, sequence, |totals| {
                        totals.notification_failed = totals.notification_failed.saturating_add(1);
                    });
                }
            }
        }
        if let Some(reporter) = self.post_commit_task_reporter.as_ref() {
            match outcome {
                NotificationOutcome::Completed => {
                    reporter.tick_succeeded();
                }
                NotificationOutcome::Deferred | NotificationOutcome::Failed => {
                    reporter.tick_failed();
                }
            }
        }
        self.mark_sequence_completed(sequence);
        self.changed.notify_waiters();
    }

    pub(super) fn log_gap(&self, reason: EvidenceGapReason, now: i64) {
        let decision = self
            .log_throttle
            .lock()
            .expect("evidence writer log throttle lock poisoned")
            .observe_gap(reason, now);
        if let FailureLogDecision::Emit { occurrences } = decision {
            if reason.is_writer_rejection() {
                crate::warn_event!(
                    "persistence.request_evidence_writer_rejected",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            } else if reason.is_database_gap() {
                crate::warn_event!(
                    "persistence.request_evidence_database_gap",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            } else {
                crate::warn_event!(
                    "persistence.request_evidence_gap",
                    reason = reason.as_str(),
                    occurrences = occurrences,
                );
            }
        }
    }

    pub(super) fn push_gap(
        state: &mut WriterRuntimeState,
        _sequence: SubmissionSequence,
        request_id: &RequestRecordId,
        reason: EvidenceGapReason,
        attempt_count: u32,
        error_category: Option<EvidenceErrorCategory>,
        observed_at: i64,
    ) {
        state.gap_total = state.gap_total.saturating_add(1);
        let count = state.gaps_by_reason.entry(reason).or_default();
        *count = count.saturating_add(1);
        if reason == EvidenceGapReason::WorkerPanicked {
            state.worker_panics = state.worker_panics.saturating_add(1);
        }
        if state.recent_gaps.len() == RECENT_EVIDENCE_GAP_LIMIT {
            state.recent_gaps.pop_front();
        }
        state.recent_gaps.push_back(EvidenceGapSample {
            request_id: request_id.clone(),
            observed_at,
            reason,
            attempt_count,
            error_category,
        });
    }
}
