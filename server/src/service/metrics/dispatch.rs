//! One bounded dispatch envelope per existing Metrics owner. Durable PENDING
//! markers remain recovery authority; this queue only preserves untried work.
use super::types::MetricsWorkerTickResult;
use cyder_database::{
    query_v2::QueryV2Repository,
    runtime::{DatabaseBackendKind, DatabaseRuntime},
    statistics::{
        StatisticsBatchContinuation, StatisticsBatchControl, StatisticsBatchResult,
        StatisticsIngestOutcome, StatisticsPendingRequest, StatisticsRepository,
        StatisticsRequestCursor,
    },
};
use cyder_tools::log::warn;
use futures::{StreamExt, stream::FuturesUnordered};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const CAPACITY: usize = 833;
const BATCH: usize = 32;

#[derive(Default)]
pub(super) struct DispatchState {
    ready: VecDeque<Work>,
    retry: VecDeque<Work>,
    history: Option<StatisticsRequestCursor>,
    watermark: Option<StatisticsRequestCursor>,
    #[cfg(test)]
    hooks: Option<Arc<TestHooks>>,
}
#[derive(Clone)]
struct Work {
    requests: Vec<StatisticsPendingRequest>,
    continuation: Option<StatisticsBatchContinuation>,
}
impl DispatchState {
    fn ids(&self) -> BTreeSet<i64> {
        self.ready
            .iter()
            .chain(&self.retry)
            .flat_map(|w| w.requests.iter())
            .map(|r| r.cursor.request_record_id)
            .collect()
    }
    fn len(&self) -> usize {
        self.ready
            .iter()
            .chain(&self.retry)
            .map(|w| w.requests.len())
            .sum()
    }
    fn enqueue(&mut self, candidates: Vec<StatisticsPendingRequest>, fresh: bool) -> bool {
        let mut known = self.ids();
        let candidates: Vec<_> = candidates
            .into_iter()
            .filter(|r| known.insert(r.cursor.request_record_id))
            .collect();
        // New arrivals get one batch before history. Unstarted ordinary work
        // can return to durable discovery; a split continuation is never evicted.
        while self.len() + candidates.len() > CAPACITY {
            if let Some(index) = self.ready.iter().rposition(|w| w.continuation.is_none()) {
                self.ready.remove(index);
                self.history = None;
            } else {
                break;
            }
        }
        let available = CAPACITY.saturating_sub(self.len());
        let admitted_all = candidates.len() <= available;
        #[cfg(test)]
        let width = self.hooks.as_ref().map_or(BATCH, |h| h.width);
        #[cfg(not(test))]
        let width = BATCH;
        let chunks: Vec<_> = candidates
            .into_iter()
            .take(available)
            .collect::<Vec<_>>()
            .chunks(width)
            .map(|requests| Work {
                requests: requests.to_vec(),
                continuation: None,
            })
            .collect();
        if fresh {
            for work in chunks.into_iter().rev() {
                self.ready.push_front(work);
            }
        } else {
            self.ready.extend(chunks);
        }
        admitted_all
    }
}

// Restores queue ownership even when the envelope unwinds. In-flight roots
// remain in `active` until a receipt has been incorporated.
struct QueueOwner {
    shared: Arc<Mutex<DispatchState>>,
    state: DispatchState,
    active: Vec<Work>,
}
impl Drop for QueueOwner {
    fn drop(&mut self) {
        for work in self.active.drain(..).rev() {
            self.state.ready.push_front(work);
        }
        *self.shared.lock().unwrap_or_else(|e| e.into_inner()) = std::mem::take(&mut self.state);
    }
}
struct CancelOnDrop(StatisticsBatchControl);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
fn stopped(control: &StatisticsBatchControl, deadline: Instant) -> bool {
    control.is_cancelled() || Instant::now() >= deadline
}

pub(super) async fn tick(
    database: Arc<DatabaseRuntime>,
    shared: Arc<Mutex<DispatchState>>,
    guard: tokio::sync::OwnedMutexGuard<()>,
) -> MetricsWorkerTickResult {
    #[cfg(test)]
    let budget = shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hooks
        .as_ref()
        .map_or(Duration::from_secs(5), |h| h.budget);
    #[cfg(not(test))]
    let budget = Duration::from_secs(5);
    let deadline = Instant::now() + budget;
    let guard = Arc::new(guard);
    let control = StatisticsBatchControl::new(deadline).with_owner_guard(Arc::clone(&guard));
    let _cancellation = CancelOnDrop(control.clone());
    // Caller cancellation only closes dispatch. This finite envelope retains
    // the gate and consumes every accepted owner's receipt before releasing it.
    tokio::spawn(async move {
        let _guard = guard;
        run(database, shared, control, deadline).await
    })
    .await
    .unwrap_or_else(|_| MetricsWorkerTickResult {
        failed: 1,
        ..Default::default()
    })
}

async fn execute(
    database: Arc<DatabaseRuntime>,
    mut work: Work,
    now: i64,
    control: StatisticsBatchControl,
    deadline: Instant,
    #[cfg(test)] hooks: Option<Arc<TestHooks>>,
) -> (Work, Option<StatisticsBatchResult>, u64) {
    #[cfg(test)]
    if let Some(hooks) = &hooks {
        hooks.observed.lock().unwrap().push(
            work.requests
                .iter()
                .map(|r| r.cursor.request_record_id)
                .collect(),
        );
        if !hooks.paused.swap(true, std::sync::atomic::Ordering::AcqRel) {
            hooks.entered.notify_one();
        }
        if hooks.hold.load(std::sync::atomic::Ordering::Acquire) {
            hooks.resume.acquire().await.unwrap().forget();
        }
    }
    let mut failed = 0;
    let mut rejected = Vec::new();
    for request in &mut work.requests {
        if stopped(&control, deadline) {
            return (work, None, failed);
        }
        if request.request_pending {
            match QueryV2Repository::ingest_metrics(
                &database,
                request.cursor.request_record_id,
                now,
            )
            .await
            {
                Ok(_) => request.request_pending = false,
                Err(error) => {
                    #[cfg(test)]
                    eprintln!(
                        "statistics_worker_failure id={} stage=legacy_metrics error={error}",
                        request.cursor.request_record_id
                    );
                    #[cfg(not(test))]
                    let _ = error;
                    rejected.push(request.cursor.request_record_id);
                    failed += 1;
                }
            }
        }
    }
    if !rejected.is_empty() {
        // Preserve the rejected candidates for another round. The caller
        // separates these from a successful batch using its committed IDs.
        // A continuation already has REQUEST ingested and cannot reach here.
        let ids: Vec<_> = work
            .requests
            .iter()
            .filter(|r| !rejected.contains(&r.cursor.request_record_id))
            .map(|r| r.cursor.request_record_id)
            .collect();
        if ids.is_empty() || stopped(&control, deadline) {
            return (work, None, failed);
        }
        let report =
            StatisticsRepository::ingest_request_batch_controlled(&database, ids, now, control)
                .await;
        return match report {
            Ok(r) => (work, Some(r), failed),
            Err(error) => {
                #[cfg(test)]
                eprintln!("statistics_worker_failure stage=batch_boundary error={error}");
                #[cfg(not(test))]
                let _ = error;
                (work, None, failed + 1)
            }
        };
    }
    if stopped(&control, deadline) {
        return (work, None, failed);
    }
    let report = match work.continuation.take() {
        Some(continuation) => {
            StatisticsRepository::resume_request_batch(&database, continuation, now, control).await
        }
        None => {
            let ids: Vec<_> = work
                .requests
                .iter()
                .map(|r| r.cursor.request_record_id)
                .collect();
            StatisticsRepository::ingest_request_batch_controlled(&database, ids, now, control)
                .await
        }
    };
    match report {
        Ok(r) => (work, Some(r), failed),
        Err(error) => {
            #[cfg(test)]
            eprintln!("statistics_worker_failure stage=batch_boundary error={error}");
            #[cfg(not(test))]
            let _ = error;
            (work, None, failed + 1)
        }
    }
}

async fn run(
    database: Arc<DatabaseRuntime>,
    shared: Arc<Mutex<DispatchState>>,
    control: StatisticsBatchControl,
    deadline: Instant,
) -> MetricsWorkerTickResult {
    let state = std::mem::take(&mut *shared.lock().unwrap_or_else(|e| e.into_inner()));
    let mut owner = QueueOwner {
        shared,
        state,
        active: Vec::new(),
    };
    let mut result = MetricsWorkerTickResult::default();
    let now = chrono::Utc::now().timestamp_millis().max(0);
    let retries = std::mem::take(&mut owner.state.retry);
    owner.state.ready.extend(retries);
    if !stopped(&control, deadline) {
        if let Err(error) = StatisticsRepository::scan_rebuild_batch(&database, 500, now).await {
            #[cfg(test)]
            eprintln!("statistics_worker_failure stage=rebuild_scan error={error}");
            #[cfg(not(test))]
            let _ = error;
            result.failed += 1;
        }
    }
    if !stopped(&control, deadline) {
        match StatisticsRepository::request_discovery_watermark(&database).await {
            Ok(upper) => {
                if let Some(previous) = owner.state.watermark {
                    if !stopped(&control, deadline) {
                        match StatisticsRepository::pending_requests_page(
                            &database,
                            Some(previous),
                            upper,
                            BATCH,
                        )
                        .await
                        {
                            Ok(candidates) => {
                                let next = if candidates.len() == BATCH {
                                    candidates.last().map(|r| r.cursor)
                                } else {
                                    upper
                                };
                                if owner.state.enqueue(candidates, true) {
                                    owner.state.watermark = next;
                                }
                            }
                            Err(error) => {
                                #[cfg(test)]
                                eprintln!(
                                    "statistics_worker_failure stage=fresh_discovery error={error}"
                                );
                                #[cfg(not(test))]
                                let _ = error;
                                result.failed += 1;
                            }
                        }
                    }
                } else {
                    owner.state.watermark = upper;
                }
            }
            Err(error) => {
                #[cfg(test)]
                eprintln!("statistics_worker_failure stage=watermark error={error}");
                #[cfg(not(test))]
                let _ = error;
                result.failed += 1;
            }
        }
    }
    if !stopped(&control, deadline) {
        let available = (CAPACITY - BATCH).saturating_sub(owner.state.len());
        if available > 0 {
            match StatisticsRepository::pending_requests_page(
                &database,
                owner.state.history,
                None,
                available,
            )
            .await
            {
                Ok(candidates) => {
                    owner.state.history = if candidates.len() == available {
                        candidates.last().map(|r| r.cursor)
                    } else {
                        None
                    };
                    owner.state.enqueue(candidates, false);
                }
                Err(error) => {
                    #[cfg(test)]
                    eprintln!("statistics_worker_failure stage=history_discovery error={error}");
                    #[cfg(not(test))]
                    let _ = error;
                    result.failed += 1;
                }
            }
        }
    }
    let concurrency = if database.backend() == DatabaseBackendKind::Postgres {
        2
    } else {
        1
    };
    let mut pending = FuturesUnordered::new();
    loop {
        while pending.len() < concurrency && !stopped(&control, deadline) {
            let Some(work) = owner.state.ready.pop_front() else {
                break;
            };
            owner.active.push(work.clone());
            pending.push(execute(
                Arc::clone(&database),
                work,
                now,
                control.clone(),
                deadline,
                #[cfg(test)]
                owner.state.hooks.clone(),
            ));
        }
        let Some((work, report, failed)) = pending.next().await else {
            break;
        };
        let root = work.requests[0].cursor.request_record_id;
        if let Some(index) = owner
            .active
            .iter()
            .position(|w| w.requests[0].cursor.request_record_id == root)
        {
            owner.active.remove(index);
        }
        result.failed += failed;
        match report {
            None => owner.state.retry.push_back(work),
            Some(report) => {
                if let Some((id, cause)) = report.failed.first() {
                    #[cfg(test)]
                    eprintln!("statistics_worker_failure id={id} stage=statistics error={cause:?}");
                    warn!(
                        "Statistics batch isolated {} failed requests; first request {}: {}",
                        report.failed.len(),
                        id,
                        cause
                    );
                }
                if let Some(cause) = &report.stopped_with {
                    #[cfg(test)]
                    eprintln!("statistics_worker_failure stage=batch_stopped error={cause:?}");
                    warn!(
                        "Statistics batch stopped with {} deferred requests: {}",
                        report.deferred.len(),
                        cause
                    );
                }
                accept(&mut owner.state, work, report, &mut result);
            }
        }
    }
    let deferred = owner.state.len();
    if deferred > 0 || stopped(&control, deadline) {
        warn!(
            "Statistics tick deferred {} requests; dispatch budget ended: {}",
            deferred,
            stopped(&control, deadline)
        );
    } else if StatisticsRepository::complete_rebuild_if_drained(&database, now)
        .await
        .is_err()
    {
        result.failed += 1;
    }
    result
}

fn accept(
    state: &mut DispatchState,
    work: Work,
    report: StatisticsBatchResult,
    result: &mut MetricsWorkerTickResult,
) {
    let mut unresolved: BTreeSet<_> = work
        .requests
        .iter()
        .map(|r| r.cursor.request_record_id)
        .collect();
    for request in &report.committed {
        unresolved.remove(&request.request_record_id);
        let pending_count = work
            .requests
            .iter()
            .find(|r| r.cursor.request_record_id == request.request_record_id)
            .map(|r| r.pending_count)
            .unwrap_or(0);
        let mut inserted = 0;
        let mut pending = 0;
        for (_, outcome) in &request.outcomes {
            match outcome {
                StatisticsIngestOutcome::Inserted => inserted += 1,
                StatisticsIngestOutcome::Pending => pending += 1,
                StatisticsIngestOutcome::Existing => {}
            }
        }
        result.processed += inserted;
        result.skipped += (pending_count as u64).saturating_sub(inserted + pending);
        if pending > 0 {
            result.failed += pending;
            unresolved.insert(request.request_record_id);
        }
    }
    result.failed += report.failed.len() as u64 + u64::from(report.stopped_with.is_some());
    if let Some(continuation) = report.continuation {
        let ids: BTreeSet<_> = continuation.request_ids().into_iter().collect();
        let requests: Vec<_> = work
            .requests
            .iter()
            .filter(|r| ids.contains(&r.cursor.request_record_id))
            .copied()
            .collect();
        for id in ids {
            unresolved.remove(&id);
        }
        state.ready.push_back(Work {
            requests,
            continuation: Some(continuation),
        });
    }
    let requests: Vec<_> = work
        .requests
        .into_iter()
        .filter(|r| unresolved.contains(&r.cursor.request_record_id))
        .collect();
    if !requests.is_empty() {
        state.retry.push_back(Work {
            requests,
            continuation: None,
        });
    }
}

#[cfg(test)]
struct TestHooks {
    width: usize,
    budget: Duration,
    paused: std::sync::atomic::AtomicBool,
    hold: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    resume: tokio::sync::Semaphore,
    observed: Mutex<Vec<Vec<i64>>>,
}
#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
