use std::{future::Future, sync::Arc};

use crate::service::{
    app_state::{AppState, StateRouter},
    lifecycle::ShutdownPhase,
};
use axum::{Json, extract::State, response::IntoResponse, routing::get};
use cyder_domain::request_evidence::EvidenceWriterLifecycle;
use serde::Serialize;

#[derive(Serialize)]
struct SystemStatusResponse {
    status: &'static str,
}

pub fn create_system_router() -> StateRouter {
    crate::service::app_state::create_state_router()
        .route("/health", get(health_handler))
        .route("/ready", get(ready_handler))
}

async fn health_handler() -> impl IntoResponse {
    Json(SystemStatusResponse { status: "ok" })
}

fn readiness_status(is_ready: bool) -> (&'static str, axum::http::StatusCode) {
    if is_ready {
        ("ok", axum::http::StatusCode::OK)
    } else {
        ("error", axum::http::StatusCode::SERVICE_UNAVAILABLE)
    }
}

fn dependencies_ready(
    database_ready: bool,
    evidence_writer_lifecycle: EvidenceWriterLifecycle,
) -> bool {
    database_ready && evidence_writer_lifecycle.accepting()
}

fn readiness_response(
    database_ready: bool,
    evidence_writer_lifecycle: EvidenceWriterLifecycle,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>) {
    let is_ready = dependencies_ready(database_ready, evidence_writer_lifecycle);
    readiness_response_for_status(is_ready)
}

fn readiness_response_for_status(
    is_ready: bool,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>) {
    let (overall_status, status_code) = readiness_status(is_ready);
    (
        status_code,
        Json(SystemStatusResponse {
            status: overall_status,
        }),
    )
}

async fn ready_handler(State(app_state): State<Arc<AppState>>) -> impl IntoResponse {
    ready_handler_with_probe(app_state, |app_state| async move {
        app_state.database().readiness_probe().await
    })
    .await
}

async fn ready_handler_with_probe<F, Fut>(
    app_state: Arc<AppState>,
    readiness_probe: F,
) -> (axum::http::StatusCode, Json<SystemStatusResponse>)
where
    F: FnOnce(Arc<AppState>) -> Fut,
    Fut: Future<Output = Result<(), cyder_database::error::PersistenceError>>,
{
    if app_state.lifecycle_snapshot().phase != ShutdownPhase::Running {
        log_shutdown_readiness();
        return readiness_response_for_status(false);
    }
    if app_state.portable_config_runtime().restart_required() {
        log_portable_config_restart_readiness();
        return readiness_response_for_status(false);
    }

    let database_ready = match readiness_probe(Arc::clone(&app_state)).await {
        Ok(()) => true,
        Err(_error) => {
            crate::warn_event!(
                "system.readiness_degraded",
                component = "database",
                reason = "probe_failed",
            );
            false
        }
    };
    if app_state.lifecycle_snapshot().phase != ShutdownPhase::Running {
        log_shutdown_readiness();
        return readiness_response_for_status(false);
    }
    if app_state.portable_config_runtime().restart_required() {
        log_portable_config_restart_readiness();
        return readiness_response_for_status(false);
    }

    let evidence_writer_lifecycle = app_state.evidence_writer().snapshot().lifecycle;
    if !evidence_writer_lifecycle.accepting() {
        crate::warn_event!(
            "system.readiness_degraded",
            component = "evidence_writer",
            reason = evidence_writer_lifecycle.as_str(),
        );
    }

    if app_state.portable_config_runtime().restart_required() {
        log_portable_config_restart_readiness();
        return readiness_response_for_status(false);
    }

    readiness_response(database_ready, evidence_writer_lifecycle)
}

fn log_shutdown_readiness() {
    crate::warn_event!(
        "system.readiness_degraded",
        component = "lifecycle",
        reason = "shutdown_in_progress",
    );
}

fn log_portable_config_restart_readiness() {
    crate::warn_event!(
        "system.readiness_degraded",
        component = "portable_config",
        reason = "restart_required",
    );
}

#[cfg(test)]
mod tests {
    use std::{
        env,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use axum::{
        body::to_bytes,
        extract::State,
        http::StatusCode,
        response::{IntoResponse, Response},
    };
    use serde_json::json;
    use tokio::sync::Semaphore;

    use crate::config::{CONFIG, RuntimeStateBackendType};
    use crate::service::{
        app_state::{AppState, create_test_app_state},
        lifecycle::ShutdownPhase,
        runtime::RuntimeStateBackendBundle,
    };
    use cyder_database::error::PersistenceError;
    use cyder_database::request_record::success_record_fixture;
    use cyder_database::runtime::DatabaseWorkload;
    use cyder_database::{DatabaseIoConfig, TestDatabase};
    use cyder_domain::request_evidence::{EvidenceEnvelopeV11, EvidenceWriterLifecycle};

    use super::{
        dependencies_ready, health_handler, readiness_response, readiness_status, ready_handler,
        ready_handler_with_probe,
    };

    const POSTGRES_READINESS_URL_ENV: &str = "CYDER_R322_POSTGRES_SMOKE_URL";
    const POSTGRES_READINESS_DATABASE: &str = "cyder_r322_async_boundary";
    const POSTGRES_READINESS_USER: &str = "cyder_r322";

    async fn assert_status_response(
        response: Response,
        expected_status: StatusCode,
        expected_body: serde_json::Value,
    ) {
        assert_eq!(response.status(), expected_status);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("system response body should read");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body)
                .expect("system response should be JSON"),
            expected_body
        );
    }

    fn hold_database_operation(
        app_state: &Arc<AppState>,
        workload: DatabaseWorkload,
        started: Arc<Semaphore>,
        release: Arc<Semaphore>,
    ) -> tokio::task::JoinHandle<Result<(), cyder_database::error::PersistenceError>> {
        let database = Arc::clone(app_state.database());
        tokio::spawn(async move {
            database
                .run_test_operation(workload, move || {
                    Box::pin(async move {
                        started.add_permits(1);
                        release
                            .acquire()
                            .await
                            .expect("release semaphore should remain open")
                            .forget();
                        Ok(())
                    })
                })
                .await
        })
    }

    #[tokio::test]
    async fn system_health_and_ready_responses_preserve_the_public_json_contract() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-contract.sqlite").await,
        )
        .await;
        let health = health_handler().await.into_response();
        assert_eq!(health.status(), StatusCode::OK);
        let health_body = to_bytes(health.into_body(), usize::MAX)
            .await
            .expect("health response body should read");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&health_body)
                .expect("health response should be JSON"),
            json!({"status": "ok"})
        );

        let ready = ready_handler(State(app_state)).await.into_response();
        assert_eq!(ready.status(), StatusCode::OK);
        let ready_body = to_bytes(ready.into_body(), usize::MAX)
            .await
            .expect("ready response body should read");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&ready_body)
                .expect("ready response should be JSON"),
            json!({"status": "ok"})
        );
    }

    #[tokio::test]
    async fn draining_and_all_later_phases_short_circuit_without_database_probe() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-draining-short-circuit.sqlite").await,
        )
        .await;
        app_state.select_shutdown_outcome(async {}).await;
        let probe_calls = Arc::new(AtomicUsize::new(0));
        let phases = [
            ShutdownPhase::Draining,
            ShutdownPhase::RequestGrace,
            ShutdownPhase::ForceCancel,
            ShutdownPhase::PersistenceDrain,
            ShutdownPhase::WorkerDependencyStop,
            ShutdownPhase::Exit,
        ];

        for (index, expected_phase) in phases.into_iter().enumerate() {
            assert_eq!(app_state.lifecycle_snapshot().phase, expected_phase);
            let response = ready_handler_with_probe(Arc::clone(&app_state), {
                let probe_calls = Arc::clone(&probe_calls);
                move |_| async move {
                    probe_calls.fetch_add(1, Ordering::AcqRel);
                    Ok::<(), PersistenceError>(())
                }
            })
            .await
            .into_response();
            assert_status_response(
                response,
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"status": "error"}),
            )
            .await;
            assert_eq!(probe_calls.load(Ordering::Acquire), 0);
            assert_status_response(
                health_handler().await.into_response(),
                StatusCode::OK,
                json!({"status": "ok"}),
            )
            .await;

            if let Some(next) = phases.get(index + 1) {
                app_state.advance_shutdown_phase(*next).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn portable_config_restart_latch_fails_ready_before_and_after_the_probe() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-portable-config-restart.sqlite").await,
        )
        .await;
        app_state.portable_config_runtime().mark_restart_required();
        let probe_calls = Arc::new(AtomicUsize::new(0));

        let response = ready_handler_with_probe(Arc::clone(&app_state), {
            let probe_calls = Arc::clone(&probe_calls);
            move |_| async move {
                probe_calls.fetch_add(1, Ordering::AcqRel);
                Ok::<(), PersistenceError>(())
            }
        })
        .await
        .into_response();
        assert_status_response(
            response,
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
        assert_eq!(probe_calls.load(Ordering::Acquire), 0);
        assert_status_response(
            health_handler().await.into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;

        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-portable-config-race.sqlite").await,
        )
        .await;
        let probe_calls = Arc::new(AtomicUsize::new(0));
        let response = ready_handler_with_probe(Arc::clone(&app_state), {
            let probe_calls = Arc::clone(&probe_calls);
            move |app_state| async move {
                probe_calls.fetch_add(1, Ordering::AcqRel);
                app_state.portable_config_runtime().mark_restart_required();
                Ok::<(), PersistenceError>(())
            }
        })
        .await
        .into_response();
        assert_status_response(
            response,
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
        assert_eq!(probe_calls.load(Ordering::Acquire), 1);
    }

    #[tokio::test]
    async fn readiness_probe_race_rechecks_draining_before_returning_success() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-probe-race.sqlite").await,
        )
        .await;
        let probe_started = Arc::new(Semaphore::new(0));
        let release_probe = Arc::new(Semaphore::new(0));
        let handler = tokio::spawn({
            let app_state = Arc::clone(&app_state);
            let probe_started = Arc::clone(&probe_started);
            let release_probe = Arc::clone(&release_probe);
            async move {
                ready_handler_with_probe(app_state, move |_| async move {
                    probe_started.add_permits(1);
                    release_probe
                        .acquire()
                        .await
                        .expect("probe release semaphore should remain open")
                        .forget();
                    Ok::<(), PersistenceError>(())
                })
                .await
                .into_response()
            }
        });
        probe_started
            .acquire()
            .await
            .expect("readiness probe should start")
            .forget();

        app_state.select_shutdown_outcome(async {}).await;
        release_probe.add_permits(1);
        assert_status_response(
            handler.await.expect("readiness handler should join"),
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
    }

    #[test]
    fn readiness_status_maps_only_the_public_machine_contract() {
        assert_eq!(readiness_status(true), ("ok", StatusCode::OK));
        assert_eq!(
            readiness_status(false),
            ("error", StatusCode::SERVICE_UNAVAILABLE)
        );
    }

    #[tokio::test]
    async fn readiness_truth_table_has_exact_http_and_json_for_all_dependency_states() {
        for database_ready in [true, false] {
            for lifecycle in [
                EvidenceWriterLifecycle::Open,
                EvidenceWriterLifecycle::Draining,
                EvidenceWriterLifecycle::Closed,
                EvidenceWriterLifecycle::Failed,
            ] {
                assert_eq!(
                    dependencies_ready(database_ready, lifecycle),
                    database_ready && lifecycle == EvidenceWriterLifecycle::Open,
                    "database_ready={database_ready}, lifecycle={}",
                    lifecycle.as_str()
                );
                let expected_ready = database_ready && lifecycle == EvidenceWriterLifecycle::Open;
                assert_status_response(
                    readiness_response(database_ready, lifecycle).into_response(),
                    if expected_ready {
                        StatusCode::OK
                    } else {
                        StatusCode::SERVICE_UNAVAILABLE
                    },
                    if expected_ready {
                        json!({"status": "ok"})
                    } else {
                        json!({"status": "error"})
                    },
                )
                .await;
            }
        }
    }

    #[tokio::test]
    async fn readiness_rejects_saturation_without_queueing_and_recovers_after_release() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-saturation.sqlite").await,
        )
        .await;
        let started = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let mut holders = Vec::new();
        for _ in 0..CONFIG.db_pool_size {
            holders.push(hold_database_operation(
                &app_state,
                DatabaseWorkload::Foreground,
                Arc::clone(&started),
                Arc::clone(&release),
            ));
        }
        started
            .acquire_many(CONFIG.db_pool_size)
            .await
            .expect("all database holders should start")
            .forget();
        assert_eq!(app_state.database().snapshot().waiting, 0);

        let mut probes = tokio::task::JoinSet::new();
        for _ in 0..16 {
            let app_state = Arc::clone(&app_state);
            probes.spawn(async move { ready_handler(State(app_state)).await.into_response() });
        }
        while let Some(probe) = probes.join_next().await {
            assert_status_response(
                probe.expect("concurrent readiness probe should join"),
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"status": "error"}),
            )
            .await;
        }
        assert_eq!(app_state.database().snapshot().waiting, 0);
        assert_eq!(
            health_handler().await.into_response().status(),
            StatusCode::OK,
            "liveness must remain independent from database readiness"
        );
        app_state
            .catalog()
            .get_models_catalog()
            .await
            .expect("warm catalog reads must not be globally gated by readiness");

        release.add_permits(CONFIG.db_pool_size as usize);
        for holder in holders {
            holder
                .await
                .expect("database holder should join")
                .expect("database holder should complete");
        }
        let recovered = ready_handler(State(app_state)).await.into_response();
        assert_status_response(recovered, StatusCode::OK, json!({"status": "ok"})).await;
    }

    #[tokio::test]
    async fn open_writer_load_is_ready_then_draining_and_closed_are_unready() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-writer-lifecycle.sqlite").await,
        )
        .await;
        let started = Arc::new(Semaphore::new(0));
        let release = Arc::new(Semaphore::new(0));
        let mut holders = Vec::new();
        for _ in 0..app_state.database().background_capacity() {
            holders.push(hold_database_operation(
                &app_state,
                DatabaseWorkload::Background,
                Arc::clone(&started),
                Arc::clone(&release),
            ));
        }
        started
            .acquire_many(app_state.database().background_capacity() as u32)
            .await
            .expect("all background database holders should start")
            .forget();

        let record =
            success_record_fixture("88300000-0000-4000-8000-000000000001", 1_788_288_000_000);
        let envelope =
            EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .expect("readiness Evidence fixture should freeze");
        assert!(
            app_state
                .evidence_writer()
                .admit_envelope(envelope)
                .await
                .accepted()
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let snapshot = app_state.evidence_writer().snapshot();
                if snapshot.queue_depth > 0 || snapshot.in_flight > 0 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("writer load should become observable");
        assert_eq!(
            app_state.evidence_writer().snapshot().lifecycle,
            EvidenceWriterLifecycle::Open
        );
        assert_status_response(
            ready_handler(State(Arc::clone(&app_state)))
                .await
                .into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;

        let drain = {
            let writer = Arc::clone(app_state.evidence_writer());
            tokio::spawn(async move { writer.close_and_drain().await })
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            while app_state.evidence_writer().snapshot().lifecycle
                != EvidenceWriterLifecycle::Draining
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("writer should enter DRAINING");
        assert_status_response(
            ready_handler(State(Arc::clone(&app_state)))
                .await
                .into_response(),
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;

        release.add_permits(app_state.database().background_capacity());
        for holder in holders {
            holder
                .await
                .expect("background holder should join")
                .expect("background holder should complete");
        }
        drain.await.expect("Evidence drain should join");
        assert_eq!(
            app_state.evidence_writer().snapshot().lifecycle,
            EvidenceWriterLifecycle::Closed
        );
        assert_status_response(
            ready_handler(State(app_state)).await.into_response(),
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
    }

    #[tokio::test]
    async fn closed_sqlite_runtime_is_unready_while_liveness_stays_ok() {
        let app_state = create_test_app_state(
            TestDatabase::new_sqlite_default("system-ready-database-closed.sqlite").await,
        )
        .await;
        app_state.database().close_and_drain().await;

        assert_status_response(
            ready_handler(State(app_state)).await.into_response(),
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
        assert_status_response(
            health_handler().await.into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;
    }

    #[tokio::test]
    async fn redis_to_memory_fallback_does_not_change_readiness_or_leak_topology() {
        let database = TestDatabase::new_sqlite_default("system-ready-redis-fallback.sqlite").await;
        let mut config = CONFIG.clone();
        config.runtime_state.backend = RuntimeStateBackendType::Redis;
        config.runtime_state.fallback_to_memory = true;
        config.redis = None;
        let runtime_backend = RuntimeStateBackendBundle::from_config_with_pool(
            &config,
            false,
            None,
            database.runtime(),
        )
        .await
        .expect("Redis outage should initialize the safe memory fallback");
        assert_eq!(
            runtime_backend.status.configured_backend,
            RuntimeStateBackendType::Redis
        );
        assert_eq!(
            runtime_backend.status.effective_backend,
            RuntimeStateBackendType::Memory
        );
        let app_state =
            Arc::new(AppState::new_for_test_with_runtime_backend(database, runtime_backend).await);

        assert_status_response(
            ready_handler(State(app_state)).await.into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "requires a destructive dedicated PostgreSQL 17 database"]
    async fn r8_3_postgres_readiness_http_contract() {
        let database_url = env::var(POSTGRES_READINESS_URL_ENV).unwrap_or_else(|_| {
            panic!(
                "{POSTGRES_READINESS_URL_ENV} must point to the dedicated PostgreSQL 17 database"
            )
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_READINESS_DATABASE,
            POSTGRES_READINESS_USER,
        );
        assert!(version.starts_with("17"));
        let database = TestDatabase::new_postgres_with_config(
            &database_url,
            2,
            DatabaseIoConfig {
                max_waiters: 0,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 1,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let app_state = create_test_app_state(database).await;

        assert_status_response(
            ready_handler(State(Arc::clone(&app_state)))
                .await
                .into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;
        app_state.database().close_and_drain().await;
        assert_status_response(
            ready_handler(State(app_state)).await.into_response(),
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"status": "error"}),
        )
        .await;
        assert_status_response(
            health_handler().await.into_response(),
            StatusCode::OK,
            json!({"status": "ok"}),
        )
        .await;
    }
}
