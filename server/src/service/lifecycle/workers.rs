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
    spawn_manager_session_cleanup(lifecycle, app_state);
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
    let cancellation = lifecycle.registry.cancellation();
    let handle = reporter.spawn(async move {
        crate::service::fx_rate::worker::run_supervised_fx_rate_worker(
            service,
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
