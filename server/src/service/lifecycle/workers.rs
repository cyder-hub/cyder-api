use std::sync::Arc;

use chrono::Utc;

use super::AppLifecycle;
use crate::service::app_state::AppState;
use crate::service::catalog::CatalogService;
use crate::service::lifecycle::{TaskId, TaskReporter, TaskTickOutcome};

pub(super) fn start(lifecycle: &Arc<AppLifecycle>, app_state: &Arc<AppState>) {
    if !lifecycle.registry.start_once() {
        return;
    }
    app_state.artifact_reconciler().start();
    spawn_catalog_memory_cache_cleanup(lifecycle, app_state);
    spawn_metrics_reconciliation(lifecycle, app_state);
    spawn_cost_analysis_reconciliation(lifecycle, app_state);
    spawn_manager_session_cleanup(lifecycle, app_state);
    if lifecycle.policy.operations {
        spawn_operations(lifecycle, app_state);
    }
    if lifecycle.policy.fx_rate {
        spawn_fx_rate(lifecycle, app_state);
    }
    if lifecycle.policy.credit_replenishment {
        spawn_credit_replenishment(lifecycle, app_state);
    }
    if lifecycle.policy.credit_runtime {
        spawn_credit_runtime_reconciliation(lifecycle, app_state);
    }
}

fn spawn_catalog_memory_cache_cleanup(lifecycle: &AppLifecycle, app_state: &AppState) {
    if !app_state.catalog().memory_cache_cleanup_enabled() {
        return;
    }
    let reporter = lifecycle
        .task_reporter(TaskId::CatalogMemoryCacheCleanup)
        .expect("Catalog Memory Cache cleanup must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let catalog = Arc::clone(app_state.catalog());
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn(async move {
        run_catalog_memory_cache_cleanup(catalog, cancellation, worker_reporter).await;
    });
    lifecycle.registry.push_supervised(handle);
}

async fn run_catalog_memory_cache_cleanup(
    catalog: Arc<CatalogService>,
    cancellation: tokio_util::sync::CancellationToken,
    reporter: TaskReporter,
) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
    loop {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => break,
            _ = interval.tick() => {}
        }
        let removed = catalog.cleanup_expired_memory_cache_entries();
        reporter.tick_succeeded();
        if removed > 0 {
            crate::debug_event!(
                "cache.catalog.memory_cleanup_completed",
                removed_count = removed,
            );
        }
    }
}

fn spawn_fx_rate(lifecycle: &AppLifecycle, app_state: &AppState) {
    let reporter = lifecycle
        .task_reporter(TaskId::FxRateRefresh)
        .expect("FX Rate refresh must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let service = Arc::clone(app_state.fx_rate());
    let timezone = app_state.cost_analysis_timezone();
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn(async move {
        crate::service::fx_rate::worker::run_supervised_fx_rate_worker(
            service,
            timezone,
            cancellation,
            worker_reporter,
        )
        .await;
    });
    lifecycle.registry.push_supervised(handle);
}

fn spawn_credit_replenishment(lifecycle: &AppLifecycle, app_state: &AppState) {
    let reporter = lifecycle
        .task_reporter(TaskId::CreditReplenishment)
        .expect("Credit Replenishment must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let service = Arc::clone(app_state.credit_replenishment());
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn(async move {
        service.run_supervised(cancellation, worker_reporter).await;
    });
    lifecycle.registry.push_supervised(handle);
}

fn spawn_credit_runtime_reconciliation(lifecycle: &AppLifecycle, app_state: &AppState) {
    let reporter = lifecycle
        .task_reporter(TaskId::CreditRuntimeReconciliation)
        .expect("Credit Runtime reconciliation must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let service = Arc::clone(app_state.credit_runtime());
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn(async move {
        crate::service::runtime::credit::run_supervised_credit_runtime_reconciliation_worker(
            service,
            cancellation,
            worker_reporter,
        )
        .await;
    });
    lifecycle.registry.push_supervised(handle);
}

fn spawn_metrics_reconciliation(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    if !app_state.metrics().config().enabled {
        return;
    }
    let reporter = lifecycle
        .task_reporter(TaskId::MetricsReconciliation)
        .expect("Metrics reconciliation must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let app_state = Arc::clone(app_state);
    let interval_seconds = app_state
        .metrics()
        .config()
        .reconciliation_worker_interval_seconds
        .max(1);
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn({
        let app_state = Arc::clone(&app_state);
        async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
            let mut statistics_interval = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                let statistics_tick = tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => false,
                    _ = statistics_interval.tick() => true,
                };
                if statistics_tick {
                    let result = app_state.metrics().tick_statistics_worker().await;
                    if result.failed > 0 {
                        crate::warn_event!(
                            "statistics.reconciliation_worker_tick_degraded",
                            processed = result.processed,
                            skipped = result.skipped,
                            failed = result.failed,
                        );
                    }
                    continue;
                }
                let result = app_state.metrics().tick_reconciliation_worker().await;
                worker_reporter.report_tick_outcome(if result.failed == 0 {
                    TaskTickOutcome::Succeeded
                } else {
                    TaskTickOutcome::Failed
                });
                app_state
                    .process_metrics()
                    .record_metrics_reconciliation_tick(&result, Utc::now().timestamp_millis());
                if result.failed > 0 {
                    crate::warn_event!(
                        "metrics.reconciliation_worker_tick_degraded",
                        processed = result.processed,
                        skipped = result.skipped,
                        failed = result.failed
                    );
                } else if result.processed > 0 || result.skipped > 0 {
                    crate::debug_event!(
                        "metrics.reconciliation_worker_tick_completed",
                        processed = result.processed,
                        skipped = result.skipped
                    );
                }
            }
        }
    });
    lifecycle.registry.push_supervised(handle);
}

fn spawn_cost_analysis_reconciliation(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    let reporter = lifecycle
        .task_reporter(TaskId::CostAnalysisReconciliation)
        .expect("Cost Analysis reconciliation must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let app_state = Arc::clone(app_state);
    let reconciliation_interval = app_state
        .cost_analysis()
        .config()
        .reconciliation_worker_interval();
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn({
        let app_state = Arc::clone(&app_state);
        async move {
            let mut interval = tokio::time::interval(reconciliation_interval);
            let mut previous_tick_failed = false;
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = app_state.cost_analysis().reconciliation_notification().notified() => {}
                    _ = interval.tick() => {}
                }
                match app_state.cost_analysis().tick_reconciliation_worker().await {
                    Ok(result) => {
                        let counts = result.counts;
                        if counts.failed > 0 {
                            worker_reporter.report_tick_outcome(TaskTickOutcome::Failed);
                            crate::warn_event!(
                                "cost_analysis.reconciliation_worker_tick_degraded",
                                pending = counts.pending,
                                repaired = counts.repaired,
                                failed = counts.failed,
                            );
                            previous_tick_failed = true;
                        } else if counts.pending > 0 || counts.repaired > 0 || previous_tick_failed
                        {
                            worker_reporter.report_tick_outcome(TaskTickOutcome::Succeeded);
                            crate::debug_event!(
                                "cost_analysis.reconciliation_worker_tick_completed",
                                pending = counts.pending,
                                repaired = counts.repaired,
                            );
                            previous_tick_failed = false;
                        } else {
                            worker_reporter.report_tick_outcome(TaskTickOutcome::Succeeded);
                        }
                    }
                    Err(_) if !previous_tick_failed => {
                        worker_reporter.report_tick_outcome(TaskTickOutcome::Failed);
                        crate::warn_event!(
                            "cost_analysis.reconciliation_worker_tick_failed",
                            error_category = "storage_or_integrity",
                        );
                        previous_tick_failed = true;
                    }
                    Err(_) => {
                        worker_reporter.report_tick_outcome(TaskTickOutcome::Failed);
                    }
                }
            }
        }
    });
    lifecycle.registry.push_supervised(handle);
}

fn spawn_manager_session_cleanup(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    let reporter = lifecycle
        .task_reporter(TaskId::ManagerSessionCleanup)
        .expect("Manager Session cleanup must be registered before worker startup");
    let worker_reporter = reporter.clone();
    let app_state = Arc::clone(app_state);
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn({
        let app_state = Arc::clone(&app_state);
        async move {
            let period = std::time::Duration::from_secs(60 * 60);
            let mut interval =
                tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                let outcome = tick_manager_session_cleanup(&app_state).await;
                worker_reporter.report_tick_outcome(if outcome.is_some() {
                    TaskTickOutcome::Succeeded
                } else {
                    TaskTickOutcome::Failed
                });
            }
        }
    });
    lifecycle.registry.push_supervised(handle);
}

pub(super) async fn tick_manager_session_cleanup(app_state: &AppState) -> Option<usize> {
    match app_state.auth().cleanup_expired_sessions().await {
        Ok(removed) => {
            if removed > 0 {
                crate::debug_event!(
                    "user.auth.session_cleanup_completed",
                    removed_sessions = removed
                );
            }
            Some(removed)
        }
        Err(_) => {
            crate::warn_event!("user.auth.session_cleanup_failed", reason = "storage");
            None
        }
    }
}

fn spawn_operations(lifecycle: &Arc<AppLifecycle>, app_state: &Arc<AppState>) {
    for task in [TaskId::OpsEventEvaluation, TaskId::OpsNotificationDelivery] {
        let reporter = lifecycle
            .task_reporter(task)
            .expect("operations owner registered before startup");
        let worker_reporter = reporter.clone();
        let app = Arc::clone(app_state);
        let lifecycle = Arc::clone(lifecycle);
        let cancellation = lifecycle.registry.cancellation();
        let handle = reporter.spawn({
            let lifecycle = Arc::clone(&lifecycle);
            async move {
                match task {
                    TaskId::OpsEventEvaluation => {
                        run_operations_evaluation(app, lifecycle, cancellation, worker_reporter)
                            .await
                    }
                    TaskId::OpsNotificationDelivery => {
                        run_operations_delivery(app, lifecycle, cancellation, worker_reporter).await
                    }
                    _ => unreachable!(),
                }
            }
        });
        lifecycle.registry.push_supervised(handle);
    }
}
fn operations_deadline(lifecycle: &AppLifecycle) -> tokio::time::Instant {
    lifecycle.clamp_shutdown_deadline(
        tokio::time::Instant::now()
            + std::time::Duration::from_millis(
                (cyder_domain::operations::ATTEMPT_DEADLINE_MS
                    + cyder_domain::operations::EVALUATION_BUDGET_MS) as u64,
            ),
    )
}
async fn run_operations_evaluation(
    app: Arc<AppState>,
    lifecycle: Arc<AppLifecycle>,
    cancellation: tokio_util::sync::CancellationToken,
    reporter: TaskReporter,
) {
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(
        cyder_domain::operations::EVALUATION_INTERVAL_MS as u64,
    ));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! { biased; ()=cancellation.cancelled()=>break, _=interval.tick()=>{} }
        let budget = cyder_database::operations::OperationsReadBudget::default()
            .with_stop_flag(lifecycle.operations_control().stop_flag());
        let result = tokio::select! { biased; ()=cancellation.cancelled()=>break, result=app.operations_events().tick_with_budget(&app, budget.clone())=>result };
        // Cleanup shares the same absolute deadline and backend ownership.
        let retention = tokio::select! { biased; ()=cancellation.cancelled()=>break, result=app.operations_events().retention_tick(budget)=>result };
        tokio::select! { biased; ()=cancellation.cancelled()=>break, ()=app.operations_events().publish_queue_metrics()=>{} }
        match (result, retention) {
            (Ok(receipt), Ok(cleanup)) if receipt.delayed || cleanup.delayed => {
                reporter.report_tick_outcome(TaskTickOutcome::Neutral);
            }
            (Ok(_), Ok(_)) => {
                reporter.tick_succeeded();
            }
            _ => {
                reporter.tick_failed();
                crate::warn_event!(
                    "operations.evaluation_tick_failed",
                    error_category = "storage_or_integrity"
                );
            }
        }
    }
    if !app
        .operations_events()
        .drain_until(operations_deadline(&lifecycle))
        .await
    {
        // Keep the registry owner STOPPING; global deadline abort/reap reports
        // unfinished work rather than a falsely completed descendant drain.
        std::future::pending::<()>().await;
    }
}
async fn run_operations_delivery(
    app: Arc<AppState>,
    lifecycle: Arc<AppLifecycle>,
    cancellation: tokio_util::sync::CancellationToken,
    reporter: TaskReporter,
) {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous = crate::service::operations::delivery::DeliveryTickReceipt::default();
    loop {
        tokio::select! { biased; ()=cancellation.cancelled()=>break, _=interval.tick()=>{} }
        let receipt = app.operations_delivery().tick().await;
        let outcome = delivery_tick_outcome(&receipt, &previous);
        reporter.report_tick_outcome(outcome);
        if matches!(outcome, TaskTickOutcome::Failed) {
            crate::warn_event!(
                "operations.delivery_tick_failed",
                storage_failures = receipt.storage_failures,
                delivery_failures = receipt.delivery_failures
            );
        }
        if !receipt.busy {
            previous = receipt;
        }
    }
    app.operations_delivery().stop_claims().await;
    if !app
        .operations_delivery()
        .cancel_and_join_until(operations_deadline(&lifecycle))
        .await
    {
        std::future::pending::<()>().await;
    }
}

/// Remote outcomes remain notification evidence; owner health describes the
/// current storage/processing observation, not lifetime rejection counters.
pub(super) fn delivery_tick_outcome(
    receipt: &crate::service::operations::delivery::DeliveryTickReceipt,
    previous: &crate::service::operations::delivery::DeliveryTickReceipt,
) -> TaskTickOutcome {
    if receipt.busy {
        TaskTickOutcome::Neutral
    } else if receipt.storage_failures > previous.storage_failures {
        TaskTickOutcome::Failed
    } else if receipt.completed > previous.completed || receipt.healthy_idle {
        TaskTickOutcome::Succeeded
    } else {
        TaskTickOutcome::Neutral
    }
}
