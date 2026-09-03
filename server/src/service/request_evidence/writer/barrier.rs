use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct BarrierTotals {
    pub(super) inserted: u64,
    pub(super) already_persisted: u64,
    pub(super) conflicts: u64,
    pub(super) gaps: u64,
    pub(super) retry_attempts: u64,
    pub(super) notification_completed: u64,
    pub(super) notification_deferred: u64,
    pub(super) notification_failed: u64,
}

pub(super) struct FlushBarrierState {
    pub(super) totals: BarrierTotals,
    pub(super) waiters: Vec<oneshot::Sender<BarrierSnapshot>>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BarrierSnapshot {
    pub(super) completed_sequence: SubmissionSequence,
    pub(super) totals: BarrierTotals,
    pub(super) admission_waiters_high_water: usize,
}

impl WriterShared {
    pub(super) fn register_flush_barrier(
        &self,
    ) -> Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)> {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        let barrier = Self::register_barrier_locked(&mut state);
        drop(state);
        self.changed.notify_waiters();
        barrier
    }

    pub(super) fn register_barrier_locked(
        state: &mut WriterRuntimeState,
    ) -> Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)> {
        let target = SubmissionSequence::new(state.last_assigned_sequence)?;
        let (sender, receiver) = oneshot::channel();
        if state.completed_sequence >= target.get() {
            let _ = sender.send(BarrierSnapshot {
                completed_sequence: target,
                totals: Self::barrier_totals(&state),
                admission_waiters_high_water: state.admission_waiters_high_water,
            });
        } else if let Some(barrier) = state.flush_barriers.get_mut(&target.get()) {
            barrier.waiters.push(sender);
        } else {
            let totals = Self::barrier_totals(&state);
            state.flush_barriers.insert(
                target.get(),
                FlushBarrierState {
                    totals,
                    waiters: vec![sender],
                },
            );
        }
        Some((target, receiver))
    }

    pub(super) fn begin_drain(
        &self,
    ) -> (
        bool,
        Option<(SubmissionSequence, oneshot::Receiver<BarrierSnapshot>)>,
    ) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state.drain_started {
            return (false, None);
        }
        state.drain_started = true;
        if state.lifecycle == EvidenceWriterLifecycle::Open {
            state.lifecycle = EvidenceWriterLifecycle::Draining;
        }
        let barrier = Self::register_barrier_locked(&mut state);
        drop(state);
        self.changed.notify_waiters();
        (true, barrier)
    }

    pub(super) fn drain_progress(&self) -> (Option<SubmissionSequence>, BarrierTotals) {
        let state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        (
            SubmissionSequence::new(state.completed_sequence),
            Self::barrier_totals(&state),
        )
    }

    pub(super) fn barrier_totals(state: &WriterRuntimeState) -> BarrierTotals {
        BarrierTotals {
            inserted: state.inserted,
            already_persisted: state.already_persisted,
            conflicts: state.conflicts,
            gaps: state.gap_total,
            retry_attempts: state.retry_attempts,
            notification_completed: state.notification_completed,
            notification_deferred: state.notification_deferred,
            notification_failed: state.notification_failed,
        }
    }

    pub(super) fn update_barriers(
        state: &mut WriterRuntimeState,
        sequence: SubmissionSequence,
        update: impl Fn(&mut BarrierTotals),
    ) {
        for (_, barrier) in state.flush_barriers.range_mut(sequence.get()..) {
            update(&mut barrier.totals);
        }
    }

    pub(super) fn mark_sequence_completed(&self, sequence: SubmissionSequence) {
        let mut ready = Vec::new();
        {
            let mut state = self
                .state
                .lock()
                .expect("evidence writer state lock poisoned");
            let value = sequence.get();
            if value <= state.completed_sequence
                || state
                    .completed_ranges
                    .range(..=value)
                    .next_back()
                    .is_some_and(|(_, end)| value <= *end)
            {
                crate::error_event!(
                    "persistence.request_record_sequence_completed_twice",
                    sequence = value,
                );
                return;
            }

            let mut start = value;
            let mut end = value;
            if let Some((previous_start, previous_end)) = state
                .completed_ranges
                .range(..value)
                .next_back()
                .map(|(start, end)| (*start, *end))
                && previous_end.checked_add(1) == Some(value)
            {
                state.completed_ranges.remove(&previous_start);
                start = previous_start;
            }
            if let Some(next_start) = value.checked_add(1)
                && let Some(next_end) = state.completed_ranges.remove(&next_start)
            {
                end = next_end;
            }
            state.completed_ranges.insert(start, end);

            while let Some(next_start) = state.completed_sequence.checked_add(1) {
                let Some(next_end) = state.completed_ranges.remove(&next_start) else {
                    break;
                };
                state.completed_sequence = next_end;
            }

            let completed = state.completed_sequence;
            let ready_targets = state
                .flush_barriers
                .range(..=completed)
                .map(|(target, _)| *target)
                .collect::<Vec<_>>();
            for target in ready_targets {
                if let Some(barrier) = state.flush_barriers.remove(&target) {
                    let snapshot = BarrierSnapshot {
                        completed_sequence: SubmissionSequence::new(target)
                            .expect("flush barrier target should be non-zero"),
                        totals: barrier.totals,
                        admission_waiters_high_water: state.admission_waiters_high_water,
                    };
                    ready.push((barrier.waiters, snapshot));
                }
            }
        }
        for (waiters, snapshot) in ready {
            for waiter in waiters {
                let _ = waiter.send(snapshot);
            }
        }
        self.changed.notify_waiters();
    }

    pub(super) fn set_last_flush_report(&self, report: super::EvidenceFlushReport) {
        let mut state = self
            .state
            .lock()
            .expect("evidence writer state lock poisoned");
        if state
            .last_flush_report
            .as_ref()
            .is_none_or(|current| current.target_sequence <= report.target_sequence)
        {
            state.last_flush_report = Some(report);
        }
    }

    pub(super) fn set_last_drain_report(&self, report: super::EvidenceDrainReport) {
        self.state
            .lock()
            .expect("evidence writer state lock poisoned")
            .last_drain_report = Some(report);
        self.changed.notify_waiters();
    }
}
