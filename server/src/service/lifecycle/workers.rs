use std::sync::Arc;

use chrono::Utc;

use super::AppLifecycle;
use crate::service::app_state::AppState;

pub(super) fn start(lifecycle: &Arc<AppLifecycle>, app_state: &Arc<AppState>) {
    if !lifecycle.registry.start_once() {
        return;
    }
    app_state.artifact_reconciler().start();
    spawn_api_key_governance_reconciliation(lifecycle, app_state);
    spawn_metrics_reconciliation(lifecycle, app_state);
    spawn_cost_analysis_reconciliation(lifecycle, app_state);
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

fn spawn_fx_rate(lifecycle: &AppLifecycle, app_state: &AppState) {
    let service = Arc::clone(app_state.fx_rate());
    let timezone = app_state.cost_analysis_timezone();
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task(async move {
        crate::service::fx_rate::worker::run_fx_rate_worker(service, timezone, cancellation).await;
    });
    lifecycle.registry.push(handle);
}

fn spawn_credit_replenishment(lifecycle: &AppLifecycle, app_state: &AppState) {
    let service = Arc::clone(app_state.credit_replenishment());
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task(async move {
        crate::service::credit_replenishment::run_credit_replenishment_worker(
            service,
            cancellation,
        )
        .await;
    });
    lifecycle.registry.push(handle);
}

fn spawn_credit_runtime_reconciliation(lifecycle: &AppLifecycle, app_state: &AppState) {
    let service = Arc::clone(app_state.credit_runtime());
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task(async move {
        crate::service::runtime::credit::run_credit_runtime_reconciliation_worker(
            service,
            cancellation,
        )
        .await;
    });
    lifecycle.registry.push(handle);
}

fn spawn_api_key_governance_reconciliation(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    let app_state = Arc::clone(app_state);
    let interval_seconds = app_state
        .metrics()
        .config()
        .reconciliation_worker_interval_seconds
        .max(1);
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task({
        let app_state = Arc::clone(&app_state);
        async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                match app_state
                    .api_key_governance()
                    .reconcile_current_rollups()
                    .await
                {
                    Ok(reconciled) if reconciled > 0 => crate::debug_event!(
                        "api_key_governance.rollup_reconciliation_completed",
                        reconciled_api_keys = reconciled,
                    ),
                    Ok(_) => {}
                    Err(_error) => {
                        crate::warn_event!("api_key_governance.rollup_reconciliation_failed",)
                    }
                }
            }
        }
    });
    lifecycle.registry.push(handle);
}

fn spawn_metrics_reconciliation(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    if !app_state.metrics().config().enabled {
        return;
    }
    let app_state = Arc::clone(app_state);
    let interval_seconds = app_state
        .metrics()
        .config()
        .reconciliation_worker_interval_seconds
        .max(1);
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task({
        let app_state = Arc::clone(&app_state);
        async move {
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                let result = app_state.metrics().tick_reconciliation_worker().await;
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
    lifecycle.registry.push(handle);
}

fn spawn_cost_analysis_reconciliation(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    let app_state = Arc::clone(app_state);
    let reconciliation_interval = app_state
        .cost_analysis()
        .config()
        .reconciliation_worker_interval();
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task({
        let app_state = Arc::clone(&app_state);
        async move {
            let mut interval = tokio::time::interval(reconciliation_interval);
            let mut previous_tick_failed = false;
            loop {
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => break,
                    _ = interval.tick() => {}
                }
                match app_state.cost_analysis().tick_reconciliation_worker().await {
                    Ok(result) => {
                        let counts = result.counts;
                        if counts.failed > 0 {
                            crate::warn_event!(
                                "cost_analysis.reconciliation_worker_tick_degraded",
                                pending = counts.pending,
                                repaired = counts.repaired,
                                failed = counts.failed,
                            );
                            previous_tick_failed = true;
                        } else if counts.pending > 0 || counts.repaired > 0 || previous_tick_failed
                        {
                            crate::debug_event!(
                                "cost_analysis.reconciliation_worker_tick_completed",
                                pending = counts.pending,
                                repaired = counts.repaired,
                            );
                            previous_tick_failed = false;
                        }
                    }
                    Err(_) if !previous_tick_failed => {
                        crate::warn_event!(
                            "cost_analysis.reconciliation_worker_tick_failed",
                            error_category = "storage_or_integrity",
                        );
                        previous_tick_failed = true;
                    }
                    Err(_) => {}
                }
            }
        }
    });
    lifecycle.registry.push(handle);
}

fn spawn_manager_session_cleanup(lifecycle: &AppLifecycle, app_state: &Arc<AppState>) {
    let app_state = Arc::clone(app_state);
    let cancellation = lifecycle.registry.cancellation();
    let handle = app_state.infra().spawn_background_task({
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
                tick_manager_session_cleanup(&app_state).await;
            }
        }
    });
    lifecycle.registry.push(handle);
}

pub(super) async fn tick_manager_session_cleanup(app_state: &AppState) -> Option<usize> {
    match app_state.admin().auth.cleanup_expired_instances().await {
        Ok(removed) => {
            if removed > 0 {
                crate::debug_event!(
                    "manager.auth.session_cleanup_completed",
                    removed_sessions = removed
                );
            }
            Some(removed)
        }
        Err(_) => {
            crate::warn_event!("manager.auth.session_cleanup_failed", reason = "storage");
            None
        }
    }
}
