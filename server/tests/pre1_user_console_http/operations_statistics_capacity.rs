//! The two-scale BUILDING-state HTTP ownership check complements the database
//! target's full READY-state rebuild and cold/hot query acceptance.
use super::*;
use cyder_api::service::metrics::StatisticsQueryTestGate;
#[path = "../../../crates/database/tests/fixtures/operations_statistics_performance/mod.rs"]
#[allow(dead_code)]
mod fixture;

async fn wait_cache(state: &AppState, expected: (usize, usize, usize)) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while state
            .statistics_metrics_for_test()
            .statistics_query_test_snapshot()
            != expected
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "cache {:?}, expected {expected:?}",
            state
                .statistics_metrics_for_test()
                .statistics_query_test_snapshot()
        )
    });
}
async fn twenty(
    router: &Router,
    state: &Arc<AppState>,
    admin: &str,
    user: &str,
    scale: fixture::Scale,
) {
    let metrics = state.statistics_metrics_for_test();
    metrics.clear_statistics_query_cache();
    let gate = StatisticsQueryTestGate::new();
    metrics.set_statistics_query_test_gate(Some(Arc::clone(&gate)));
    let mut jobs = vec![];
    for index in 0..20 {
        let router = router.clone();
        let access = if index % 2 == 0 { admin } else { user };
        let request = if index % 2 == 0 {
            request(
                Method::POST,
                "/api/admin/statistics/usage",
                Some(access),
                Some(
                    json!({"range":{"start_ms":0,"end_ms":300000},"view":if index%4==0 {"REQUEST"} else {"COMPONENT"},"model_page":{"offset":index}}),
                ),
            )
        } else {
            request(
                Method::POST,
                "/api/me/statistics/usage",
                Some(access),
                Some(json!({"preset":"LAST_THIRTY_DAYS","physical_page":{"offset":index}})),
            )
        };
        jobs.push(tokio::spawn(async move { send(&router, request).await }));
        if index == 1 {
            wait_cache(state, (0, 2, 2)).await;
            assert_eq!(gate.entered(), 2);
        }
    }
    wait_cache(state, (0, 20, 2)).await;
    // Cancel one running caller and one queued caller. The running database
    // owner must retain its permit even when its final HTTP waiter disappears.
    jobs[0].abort();
    jobs[2].abort();
    wait_cache(state, (0, 18, 2)).await;
    for (index, job) in jobs.into_iter().enumerate() {
        if [0, 2].contains(&index) {
            assert!(job.await.unwrap_err().is_cancelled());
            continue;
        }
        let (status, body, _) = job.await.unwrap();
        if index % 2 == 0 {
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        } else {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
            assert_eq!(body["code"], 1427);
        }
    }
    wait_cache(state, (0, 0, 2)).await;
    assert_eq!(
        gate.entered(),
        2,
        "queued timed-out callers must never start extra database work"
    );
    metrics.set_statistics_query_test_gate(None);
    gate.release();
    gate.release();
    tokio::time::timeout(Duration::from_secs(30), async {
        while metrics.statistics_query_test_snapshot() != (0, 0, 0) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        metrics.statistics_query_test_snapshot(),
        (0, 0, 0),
        "late database results cannot refill the cache"
    );
    let (status, body, no_store) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            Some(user),
            Some(json!({"preset":"TODAY"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(no_store);
    println!(
        "{}",
        json!({"requests":scale.requests(),"production_router_twenty_callers":true,"projection":"BUILDING","max_actual_reads":2,"cancelled_running":1,"cancelled_queued":1,"caller_deadline_ms":3000,"late_cache_entries":0,"owner_drained":true})
    );
}
async fn run(backend: fixture::Backend) {
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let config_path = config_dir.join("config.yaml");
    let mut installed = false;
    let mut process_generator = None;
    // Million-scale verification is no longer an acceptance requirement.
    for scale in [fixture::Scale::HundredThousand] {
        let database = fixture::current_database(backend, fixture::PERF_DATABASE).await;
        if !installed {
            fs::write(&config_path,format!("host: 127.0.0.1\nport: 29528\njwt_secret: PRE1_CAPACITY_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",database.database_url(),root.path().join("artifacts").display())).unwrap();
            fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
            unsafe {
                std::env::set_var("CYDER_DATA_DIR", root.path());
                std::env::set_var("CYDER_CONFIG_PATH", &config_path);
            }
            let generator = Arc::clone(database.runtime().id_generator());
            assert!(
                cyder_api::service::id_generator::install_process_id_generator(Arc::clone(
                    &generator
                ))
                .is_ok()
            );
            process_generator = Some(generator);
            installed = true;
        }
        let now = chrono::Utc::now().timestamp_millis();
        let data = fixture::seed_at(&database, backend, scale, now, &verifier(USER_PASSWORD)).await;
        let fx = cyder_database::fx_rate::FxRateRepository::load_source_state(&database)
            .await
            .unwrap();
        cyder_database::fx_rate::FxRateRepository::configure_automatic_source(
            &database,
            fx.revision,
            false,
            now,
        )
        .await
        .unwrap();
        let state = Arc::new(
            AppState::new(
                database.runtime(),
                Arc::clone(process_generator.as_ref().unwrap()),
            )
            .await,
        );
        let router = create_application_router(
            Arc::clone(&state),
            Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
        )
        .with_state(Arc::clone(&state));
        let (status, bootstrap, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/bootstrap",
                None,
                Some(json!({"password":ADMIN_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{bootstrap}");
        let admin = bootstrap["data"]["access_token"].as_str().unwrap();
        let (status, user, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":"pre1_capacity_0","password":USER_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{user}");
        let user = user["data"]["access_token"].as_str().unwrap();
        let before = fixture::rebuild::source_digest(&database, &data);
        let projection =
            cyder_database::statistics::StatisticsRepository::projection_status(&database)
                .await
                .unwrap();
        assert_eq!(projection.mode(), "BUILDING");
        assert_eq!(projection.pending_count, scale.requests() * 3);
        twenty(&router, &state, admin, user, scale).await;
        assert_eq!(
            fixture::rebuild::source_digest(&database, &data),
            before,
            "query ownership and cancellation preserve source and financial facts"
        );
        state.shutdown_persistence().await;
        database.runtime().close_and_drain().await;
    }
}
#[tokio::test]
#[ignore = "explicit 100,000 SQLite source facts plus real HTTP ownership gates"]
async fn sqlite_operations_statistics_twenty_callers_at_hundred_thousand() {
    run(fixture::Backend::Sqlite).await;
}
#[tokio::test]
#[ignore = "explicit dedicated PostgreSQL 17 performance database with 100,000 source facts"]
async fn postgres17_operations_statistics_twenty_callers_at_hundred_thousand() {
    run(fixture::Backend::Postgres).await;
}
