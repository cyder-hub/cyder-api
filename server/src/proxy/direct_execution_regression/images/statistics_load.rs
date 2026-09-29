use super::*;
use std::io::Write;

use super::statistics_performance_fixture::{Backend, seed_history};
use axum::{
    extract::Query,
    routing::{get, post},
};
use cyder_database::DatabaseIoConfig;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

#[derive(Deserialize)]
struct CommitQuery {
    after: i64,
}

async fn committed_after(
    database: TestDatabase,
    after: i64,
) -> Vec<crate::persistence_fixture::CommittedRecord> {
    crate::persistence_fixture::committed_records_after(database, after).await
}

#[derive(Serialize)]
struct LoadState {
    pending_count: i64,
    resident_kib: Option<u64>,
    peak_resident_kib: Option<u64>,
    worker: WorkerSample,
    writer: WriterSample,
    artifact: ArtifactSample,
}

#[derive(Serialize)]
struct ArtifactSample {
    queue_depth: usize,
    in_flight: usize,
    success_total: u64,
    failure_total: u64,
    active_stream_sessions: usize,
}

#[derive(Serialize)]
struct WriterSample {
    queue_depth: usize,
    in_flight: usize,
    enqueued: u64,
    inserted: u64,
    retry_attempts: u64,
    notification_pending: usize,
    notification_completed: u64,
    notification_deferred: u64,
    notification_failed: u64,
    finalizations_active: usize,
}

#[derive(Clone, Copy, Default, Serialize)]
struct WorkerSample {
    duration_ms: u64,
    processed: u64,
    skipped: u64,
    failed: u64,
}

async fn load_state(
    database: TestDatabase,
    worker: Arc<Mutex<WorkerSample>>,
    app_state: Arc<AppState>,
) -> LoadState {
    let pending_count = crate::persistence_fixture::pending_statistics_count(database).await;
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let memory = |label: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(label))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
    };
    let snapshot = app_state.evidence_writer().snapshot();
    let artifact = app_state.artifact_writer().runtime_snapshot();
    LoadState {
        pending_count,
        resident_kib: memory("VmRSS:"),
        peak_resident_kib: memory("VmHWM:"),
        worker: *worker.lock().await,
        writer: WriterSample {
            queue_depth: snapshot.queue_depth,
            in_flight: snapshot.in_flight,
            enqueued: snapshot.enqueued,
            inserted: snapshot.inserted,
            retry_attempts: snapshot.retry_attempts,
            notification_pending: snapshot.notification_pending,
            notification_completed: snapshot.notification_completed,
            notification_deferred: snapshot.notification_deferred,
            notification_failed: snapshot.notification_failed,
            finalizations_active: snapshot.finalizations_active,
        },
        artifact: ArtifactSample {
            queue_depth: artifact.queue_depth,
            in_flight: artifact.in_flight,
            success_total: artifact.success_total,
            failure_total: artifact.failure_total,
            active_stream_sessions: artifact.active_stream_sessions,
        },
    }
}

pub(super) async fn seed_source_history(database: &TestDatabase, backend: Backend, count: i64) {
    seed_history(
        database,
        backend,
        count,
        chrono::Utc::now().timestamp_millis(),
    )
    .await;
    let account_rows = match backend {
        Backend::Sqlite => {
            "WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM seq WHERE n<99)"
        }
        Backend::Postgres => "WITH seq AS (SELECT generate_series(0,99) AS n)",
    };
    let credential_hash = match backend {
        Backend::Sqlite => "printf('%064x',id)",
        Backend::Postgres => "lpad(to_hex(id),64,'0')",
    };
    database
        .execute_batch(format!(
            "UPDATE api_key SET current_name='perf_key_' || CAST(id-8000 AS TEXT) WHERE id BETWEEN 8000 AND 8099; \
             UPDATE api_key_credential SET api_key_hash={credential_hash} WHERE api_key_id BETWEEN 8000 AND 8099; \
             UPDATE provider SET deleted_at=1 WHERE id BETWEEN 1000 AND 1019; \
             UPDATE model SET deleted_at=1 WHERE id BETWEEN 4000 AND 4099; \
             {account_rows} INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) SELECT 12000+n,8000+n,'USD','OPEN',0,1,1 FROM seq; \
             {account_rows} INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) SELECT 12000+n,0,0,0,0,1 FROM seq;"
        ))
        .await
        .unwrap();
}

async fn serve_load_fixture(backend: Backend) {
    let count = std::env::var("CYDER_STATISTICS_PERF_COUNT")
        .ok()
        .map(|value| value.parse::<i64>().unwrap())
        .unwrap_or(1_000_000);
    let artifact_workers = std::env::var("CYDER_STATISTICS_LOAD_ARTIFACT_WORKERS")
        .ok()
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(8);
    let pool_size = std::env::var("CYDER_STATISTICS_LOAD_DB_POOL_SIZE")
        .ok()
        .map(|value| value.parse::<u32>().unwrap())
        .unwrap_or(5);
    let worker_interval_ms = std::env::var("CYDER_STATISTICS_LOAD_WORKER_INTERVAL_MS")
        .ok()
        .map(|value| value.parse::<u64>().unwrap())
        .unwrap_or(1_000);
    let database = match backend {
        Backend::Sqlite => {
            TestDatabase::new_sqlite(
                "statistics-live-load.sqlite",
                pool_size,
                DatabaseIoConfig::default(),
            )
            .await
        }
        Backend::Postgres => {
            let url =
                std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL 17 URL");
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_user_foundation_test",
                "postgres",
            );
            TestDatabase::new_postgres_with_config(&url, pool_size, DatabaseIoConfig::default())
                .await
        }
    };
    let upstream_body = json!({
        "id":"load-chat","object":"chat.completion","created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}
    });
    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", upstream_listener.local_addr().unwrap());
    let upstream_task = tokio::spawn(async move {
        axum::serve(
            upstream_listener,
            axum::Router::new().fallback(any(move || {
                let body = upstream_body.clone();
                async move { axum::Json(body) }
            })),
        )
        .await
        .unwrap();
    });
    let fixture = ImageRouterFixture::new_for_statistics_live_load(
        database.clone(),
        &upstream_url,
        artifact_workers,
        backend,
        count,
    )
    .await;
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            database.database_url(),
            Duration::from_secs(5),
        )
        .expect("statistics load fixture should migrate to User login schema"),
    );
    let same_user_key = fixture
        .app_state
        .admin()
        .user
        .issue_key(
            fixture.downstream_user_id,
            crate::service::admin::user::CreateUserKeyRequest {
                name: "statistics load same User Key".into(),
                description: None,
                default_action: Action::Allow,
                is_enabled: true,
                expires_at: None,
                acl_rules: Vec::new(),
            },
        )
        .await
        .unwrap();
    let other_user = fixture
        .app_state
        .auth()
        .create_user(crate::service::auth::CreateLoginUser {
            username: "statistics_load_other".into(),
            nickname: "Statistics load other".into(),
            currency: Some(cyder_domain::credit::AccountCurrency::Usd),
            opening_balance_micros: 1_000_000,
        })
        .await
        .unwrap();
    let other_user_key = fixture
        .app_state
        .admin()
        .user
        .issue_key(
            other_user.user_id,
            crate::service::admin::user::CreateUserKeyRequest {
                name: "statistics load other User Key".into(),
                description: None,
                default_action: Action::Allow,
                is_enabled: true,
                expires_at: None,
                acl_rules: Vec::new(),
            },
        )
        .await
        .unwrap();
    let metrics = Arc::clone(fixture.app_state.metrics());
    let worker_last = Arc::new(Mutex::new(WorkerSample::default()));
    let worker_last_write = Arc::clone(&worker_last);
    let worker_stop = Arc::new(Notify::new());
    let worker_stop_signal = Arc::clone(&worker_stop);
    let worker = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(worker_interval_ms));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let started = Instant::now();
                    let result = metrics.tick_statistics_worker().await;
                    *worker_last_write.lock().await = WorkerSample {
                        duration_ms: started.elapsed().as_millis() as u64,
                        processed: result.processed,
                        skipped: result.skipped,
                        failed: result.failed,
                    };
                }
                _ = worker_stop_signal.notified() => break,
            }
        }
    });
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("statistics load manager password")
        .await
        .unwrap();
    let identity = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default()));
    let app = crate::controller::create_application_router_with_public_dir(
        Arc::clone(&fixture.app_state),
        identity,
        concat!(env!("CARGO_MANIFEST_DIR"), "/../front/dist"),
    );
    let shutdown = Arc::new(Notify::new());
    let stop = Arc::clone(&shutdown);
    let commits_database = database.clone();
    let state_database = database.clone();
    let worker_last_read = Arc::clone(&worker_last);
    let state_app = Arc::clone(&fixture.app_state);
    let app = app
        .route(
            "/load/commits",
            get(move |Query(query): Query<CommitQuery>| {
                let database = commits_database.clone();
                async move { axum::Json(committed_after(database, query.after).await) }
            }),
        )
        .route(
            "/load/state",
            get(move || {
                let database = state_database.clone();
                let worker = Arc::clone(&worker_last_read);
                let app_state = Arc::clone(&state_app);
                async move { axum::Json(load_state(database, worker, app_state).await) }
            }),
        )
        .route(
            "/load/shutdown",
            post(move || {
                let stop = Arc::clone(&stop);
                async move {
                    stop.notify_one();
                    StatusCode::OK
                }
            }),
        )
        .with_state(Arc::clone(&fixture.app_state));
    // TestAppStateBuilder pins its browser origin to this loopback address.
    let listener = TcpListener::bind("127.0.0.1:29528").await.unwrap();
    let address = listener.local_addr().unwrap();
    println!(
        "STATISTICS_LOAD_READY={}",
        json!({
            "backend":match backend {Backend::Sqlite=>"sqlite",Backend::Postgres=>"postgres17"},
            "base_url":format!("http://{address}"),
            "proxy_key":fixture.downstream_key(),
            "proxy_keys":[
                {"secret":fixture.downstream_key(),"user_id":fixture.downstream_user_id,"key_id":fixture.downstream_key_id},
                {"secret":same_user_key.api_key,"user_id":fixture.downstream_user_id,"key_id":same_user_key.key.id},
                {"secret":other_user_key.api_key,"user_id":other_user.user_id,"key_id":other_user_key.key.id},
            ],
            "manager_token":tokens.access_token,
            "manager_refresh_token":tokens.mediator_token,
            "model":fixture.requested_model(),
        "history_rows":count,
        "artifact_worker_concurrency":artifact_workers,
        "db_pool_size":pool_size,
        })
    );
    std::io::stdout().flush().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            tokio::time::timeout(Duration::from_secs(900), shutdown.notified())
                .await
                .expect("statistics load driver must stop the server");
        })
        .await
        .unwrap();
    });
    server.await.unwrap();
    worker_stop.notify_one();
    worker.await.unwrap();
    fixture.close().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}

#[tokio::test]
#[ignore = "million-row SQLite 180-second live load, driven by scripts/statistics-load.mjs"]
async fn sqlite_statistics_live_load_server() {
    serve_load_fixture(Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "guarded PostgreSQL 17 180-second live load, driven by scripts/statistics-load.mjs"]
async fn postgres17_statistics_live_load_server() {
    serve_load_fixture(Backend::Postgres).await;
}
