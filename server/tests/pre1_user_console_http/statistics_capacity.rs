//! Fixed million-row production assembly acceptance. Ordinary runs ignore it.
use super::*;
use cyder_api::service::metrics::StatisticsQueryTestGate;
use std::time::Instant;

#[path = "../../../crates/database/tests/fixtures/self_statistics_performance/mod.rs"]
#[allow(dead_code)]
mod fixture;

async fn login(router: &Router, username: &str, password: &str) -> String {
    let (status, body, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":username,"password":password})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"]["access_token"].as_str().unwrap().to_owned()
}

async fn renew_measured_subject(router: &Router, access: &mut String, issued: &mut Instant) {
    // The complete acceptance can outlast the normal ten-minute access token.
    // Real reauthentication occurs between cases, outside all latency samples;
    // production credential lifetimes and the query budget remain unchanged.
    if issued.elapsed() >= Duration::from_secs(240) {
        *access = login(router, "pre1_capacity_0", USER_PASSWORD).await;
        *issued = Instant::now();
        println!(
            "{}",
            json!({"capacity_subject_reauthenticated":true,"outside_query_measurements":true})
        );
    }
}

fn assert_safe(value: &Value) {
    assert_eq!(value["code"], 0, "{value}");
    let value = &value["data"];
    assert!(value["trend"].as_array().unwrap().len() <= 1000);
    for name in ["physical", "logical"] {
        assert!(value[name]["items"].as_array().unwrap().len() <= 100);
    }
    for name in [
        "upper_received_at",
        "cursor_received_at",
        "upper_request_record_id",
        "cursor_request_record_id",
        "last_success_at",
        "user_id",
    ] {
        assert!(value["projection"].get(name).is_none());
    }
}

fn check_usage(
    value: &Value,
    fixture: &fixture::Fixture,
    user_index: usize,
    preset: cyder_domain::statistics::self_statistics::SelfStatisticsPreset,
    filters: cyder_domain::statistics::self_statistics::SelfStatisticsFilters,
) {
    use cyder_domain::statistics::self_statistics::SelfStatisticsTotals;
    assert_safe(value);
    let actual = &value["data"];
    let mut f = fixture.clone();
    f.as_of_ms = actual["as_of_ms"].as_i64().unwrap();
    let mut query = fixture::verify::query(&f, user_index, preset, filters);
    // Production uses the exact current as_of, whereas the fixed source end
    // was captured before the seed. The trailing buckets correctly remain zero.
    query.buckets = actual["trend"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| cyder_database::statistics::StatisticsBucketRange {
            start_ms: point["start_ms"].as_i64().unwrap(),
            end_ms: point["end_ms"].as_i64().unwrap(),
        })
        .collect();
    let expected = fixture::verify::expected(&f, &query);
    let check = |value: &Value, totals: &SelfStatisticsTotals| {
        assert_eq!(
            value["requests"]["total"].as_u64().unwrap(),
            totals.requests.total_count().unwrap()
        );
        assert_eq!(
            value["requests"]["success"].as_u64().unwrap(),
            totals.requests.success_count
        );
        assert_eq!(
            value["requests"]["error"].as_u64().unwrap(),
            totals.requests.error_count
        );
        assert_eq!(
            value["requests"]["cancelled"].as_u64().unwrap(),
            totals.requests.cancelled_count
        );
        for (name, wanted) in [
            ("uncached_input", totals.tokens.uncached_input),
            ("cache_write_input", totals.tokens.cache_write_input),
            ("cache_read_input", totals.tokens.cache_read_input),
            ("output", totals.tokens.output),
        ] {
            assert_eq!(
                value["tokens"][name]["known_sum"],
                wanted.known_sum.to_string()
            );
            assert_eq!(
                value["tokens"][name]["known_samples"].as_u64().unwrap(),
                wanted.known_samples
            );
            assert_eq!(
                value["tokens"][name]["unknown_samples"].as_u64().unwrap(),
                wanted.unknown_samples
            );
        }
        assert_eq!(
            value["wallet"]["unknown_requests"].as_u64().unwrap(),
            totals.wallet.unknown_requests
        );
        assert_eq!(value["wallet"]["known_debit_picos"], "0");
        if totals.wallet.unknown_requests == 0 {
            assert_eq!(value["wallet"]["complete_debit_picos"], "0");
        } else {
            assert!(value["wallet"]["complete_debit_picos"].is_null());
        }
    };
    check(&actual["totals"], &expected.totals);
    for (point, wanted) in actual["trend"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&expected.trend)
    {
        check(&point["totals"], wanted);
    }
    for (name, wanted) in [
        ("physical", &expected.physical),
        ("logical", &expected.logical),
    ] {
        assert_eq!(actual[name]["total"].as_i64().unwrap(), wanted.len() as i64);
        let mut ordered = wanted.iter().collect::<Vec<_>>();
        ordered.sort_by(|(a, left), (b, right)| {
            right
                .requests
                .total_count()
                .unwrap()
                .cmp(&left.requests.total_count().unwrap())
                .then_with(|| a.cmp(b))
        });
        let offset = actual[name]["offset"].as_u64().unwrap() as usize;
        let limit = actual[name]["limit"].as_u64().unwrap() as usize;
        let selected =
            &ordered[offset.min(ordered.len())..(offset.saturating_add(limit)).min(ordered.len())];
        let rows = actual[name]["items"].as_array().unwrap();
        assert_eq!(rows.len(), selected.len());
        for (row, (identity, totals)) in rows.iter().zip(selected) {
            let key = (
                row["kind"].as_str().unwrap().to_owned(),
                row["id"].as_str().map_or(0, |v| v.parse::<i64>().unwrap()),
            );
            assert_eq!(&key, *identity);
            check(&row["totals"], totals);
            if matches!(key.0.as_str(), "PHYSICAL" | "LOGICAL") {
                assert_eq!(row["name"], expected.options[&key.0][&key.1].1);
            } else {
                assert!(row["name"].is_null());
            }
        }
    }
}

fn check_context(
    value: &Value,
    data: &fixture::Fixture,
    preset: cyder_domain::statistics::self_statistics::SelfStatisticsPreset,
    kind: &str,
) {
    assert_eq!(value["code"], 0, "{value}");
    let actual = &value["data"];
    let mut f = data.clone();
    f.as_of_ms = actual["as_of_ms"].as_i64().unwrap();
    let query = fixture::verify::query(&f, 0, preset, Default::default());
    let expected = fixture::verify::expected(&f, &query);
    let empty = std::collections::BTreeMap::new();
    let wanted = expected.options.get(kind).unwrap_or(&empty);
    assert_eq!(
        actual["options"]["total"].as_i64().unwrap(),
        wanted.len() as i64
    );
    let mut ordered = wanted.iter().collect::<Vec<_>>();
    if kind == "OPERATION" {
        ordered.sort_by(|(_, (_, a)), (_, (_, b))| a.cmp(b));
    }
    let selected = &ordered[1.min(ordered.len())..21.min(ordered.len())];
    let rows = actual["options"]["items"].as_array().unwrap();
    assert_eq!(rows.len(), selected.len());
    assert!(rows.len() <= 20);
    for (row, (id, (_, name))) in rows.iter().zip(selected) {
        assert_eq!(row["kind"], kind);
        assert_eq!(row["name"], *name);
        if kind == "OPERATION" {
            assert_eq!(row["operation"], *name);
        } else {
            assert_eq!(row["id"], id.to_string());
        }
    }
}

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

async fn mixed_budget(router: &Router, state: &Arc<AppState>, admin: &str, users: &[String; 2]) {
    state
        .statistics_metrics_for_test()
        .clear_statistics_query_cache();
    let gate = StatisticsQueryTestGate::new();
    state
        .statistics_metrics_for_test()
        .set_statistics_query_test_gate(Some(Arc::clone(&gate)));
    let mut pending = Vec::new();
    for index in 0..128 {
        let router = router.clone();
        let access = if index == 0 {
            admin.to_owned()
        } else {
            users[index % 2].clone()
        };
        let query = match index {
            0 => request(
                Method::POST,
                "/api/admin/statistics/usage",
                Some(&access),
                Some(json!({"range":{"start_ms":0,"end_ms":300000}})),
            ),
            1 => request(
                Method::POST,
                "/api/me/statistics/usage",
                Some(&access),
                Some(json!({"preset":"LAST_THIRTY_DAYS","physical_page":{"offset":index}})),
            ),
            _ if index % 2 == 0 => request(
                Method::GET,
                &format!(
                    "/api/me/statistics/context?preset=LAST_THIRTY_DAYS&kind=PHYSICAL&search=capacity_{index}"
                ),
                Some(&access),
                None,
            ),
            _ => request(
                Method::POST,
                "/api/me/statistics/usage",
                Some(&access),
                Some(json!({"preset":"LAST_THIRTY_DAYS","physical_page":{"offset":index}})),
            ),
        };
        pending.push(tokio::spawn(async move { send(&router, query).await }));
        if index == 1 {
            wait_cache(state, (0, 2, 2)).await;
            assert_eq!(gate.entered(), 2);
        }
        if index > 1 && (index + 1) % 8 == 0 {
            wait_cache(state, (0, index + 1, 2)).await;
        }
    }
    wait_cache(state, (0, 128, 2)).await;
    let (status, data, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/statistics/context?kind=LOGICAL&search=overflow",
            Some(&users[0]),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{data}");
    assert_eq!(data["code"], 1426);
    pending[2].abort();
    pending[3].abort();
    wait_cache(state, (0, 126, 2)).await;
    for (index, job) in pending.into_iter().enumerate() {
        let outcome = job.await;
        if [2, 3].contains(&index) {
            assert!(outcome.unwrap_err().is_cancelled());
            continue;
        }
        let (status, data, _) = outcome.unwrap();
        if index == 0 {
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{data}");
        } else {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{data}");
            assert_eq!(data["code"], 1427);
        }
    }
    wait_cache(state, (0, 0, 2)).await;
    assert_eq!(gate.entered(), 2);
    state
        .statistics_metrics_for_test()
        .set_statistics_query_test_gate(None);
    gate.release();
    tokio::time::timeout(Duration::from_secs(10), async {
        while state
            .statistics_metrics_for_test()
            .statistics_query_test_snapshot()
            != (0, 0, 0)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let (status, value, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            Some(&users[0]),
            Some(json!({"preset":"LAST_SEVEN_DAYS"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_safe(&value);
    println!(
        "{}",
        json!({"mixed_production_api_budget":"passed","subjects":3,"max_keys":128,"max_active_reads":2,"busy_code":1426,"timeout_code":1427,"cancelled":2,"late_results_cached":0})
    );
}

async fn run(backend: fixture::Backend) {
    use cyder_domain::statistics::self_statistics::{SelfStatisticsFilters, SelfStatisticsPreset};
    let database = fixture::current_database(backend, fixture::CAPACITY_DATABASE).await;
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let config_path = config_dir.join("config.yaml");
    let artifacts = root.path().join("artifacts");
    fs::write(&config_path,format!("host: 127.0.0.1\nport: 29528\njwt_secret: PRE1_CAPACITY_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'\n",database.database_url(),artifacts.display())).unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", root.path());
        std::env::set_var("CYDER_CONFIG_PATH", &config_path);
    }
    let generator = Arc::clone(database.runtime().id_generator());
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok()
    );
    let now = chrono::Utc::now().timestamp_millis() / 1000 * 1000;
    let user_ids = fixture::create_users(&database, &verifier(USER_PASSWORD), now).await;
    let data = fixture::seed(&database, backend, user_ids, now).await;
    let fx = cyder_database::fx_rate::FxRateRepository::load_source_state(&database)
        .await
        .unwrap();
    cyder_database::fx_rate::FxRateRepository::configure_automatic_source(
        &database,
        fx.revision,
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let state = Arc::new(AppState::new(database.runtime(), generator).await);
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
    assert!(bootstrap["data"]["access_token"].is_string());
    let mut users = Vec::new();
    for index in 0..2 {
        let (status, login, _) = send(
            &router,
            request(
                Method::POST,
                "/api/auth/login/password",
                None,
                Some(json!({"username":format!("pre1_capacity_{index}"),"password":USER_PASSWORD})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{login}");
        users.push(login["data"]["access_token"].as_str().unwrap().to_owned());
    }
    let mut users: [String; 2] = users.try_into().unwrap();
    let mut subject_issued = Instant::now();
    for preset in SelfStatisticsPreset::ALL {
        for (name, filters) in [
            ("all", SelfStatisticsFilters::default()),
            ("physical-key-operation", fixture::verify::combined(false)),
            ("logical-key-operation", fixture::verify::combined(true)),
        ] {
            renew_measured_subject(&router, &mut users[0], &mut subject_issued).await;
            let model=filters.model.map(|m|match m {cyder_domain::statistics::self_statistics::SelfStatisticsModelFilter::Physical{id}=>json!({"kind":"PHYSICAL","id":id.to_string()}),cyder_domain::statistics::self_statistics::SelfStatisticsModelFilter::Logical{id}=>json!({"kind":"LOGICAL","id":id.to_string()})});
            let mut payload =
                json!({"preset":preset,"physical_page":{"limit":100},"logical_page":{"limit":100}});
            if let Some(model) = model {
                payload["filters"] =
                    json!({"model":model,"api_key_id":"8000","operation":"CONVERSATION"});
            }
            state
                .statistics_metrics_for_test()
                .clear_statistics_query_cache();
            let started = Instant::now();
            let (status, value, no_store) = send(
                &router,
                request(
                    Method::POST,
                    "/api/me/statistics/usage",
                    Some(&users[0]),
                    Some(payload.clone()),
                ),
            )
            .await;
            let cold = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(status, StatusCode::OK, "{value}");
            assert!(no_store);
            check_usage(&value, &data, 0, preset, filters);
            assert!(cold < 3000.0, "production {preset:?}/{name} cold {cold}ms");
            let before_hot = state
                .statistics_metrics_for_test()
                .statistics_query_test_counts();
            let mut samples = Vec::new();
            for _ in 0..20 {
                let started = Instant::now();
                let (status, value, no_store) = send(
                    &router,
                    request(
                        Method::POST,
                        "/api/me/statistics/usage",
                        Some(&users[0]),
                        Some(payload.clone()),
                    ),
                )
                .await;
                samples.push(started.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(status, StatusCode::OK, "{value}");
                assert!(no_store);
                check_usage(&value, &data, 0, preset, filters);
            }
            let after_hot = state
                .statistics_metrics_for_test()
                .statistics_query_test_counts();
            assert_eq!(
                (after_hot.0 - before_hot.0)
                    + (after_hot.1 - before_hot.1)
                    + (after_hot.2 - before_hot.2),
                20
            );
            samples.sort_by(f64::total_cmp);
            assert!(samples[19] < 3000.0);
            println!(
                "{}",
                json!({"backend":backend.name(),"case":format!("{preset:?}/{name}"),"cache":"production-shared-cache","cache_hits":after_hot.0-before_hot.0,"coalesced_waiters":after_hot.1-before_hot.1,"backend_reads":after_hot.2-before_hot.2,"cold_ms":cold,"p50_ms":samples[9],"p95_ms":samples[18],"max_ms":samples[19],"samples_ms":samples})
            );
        }
        for offset in [20, 100] {
            renew_measured_subject(&router, &mut users[0], &mut subject_issued).await;
            let payload = json!({"preset":preset,"physical_page":{"limit":20,"offset":offset},"logical_page":{"limit":2,"offset":2}});
            state
                .statistics_metrics_for_test()
                .clear_statistics_query_cache();
            let mut times = Vec::new();
            let mut cold = 0.0;
            let mut before_hot = (0, 0, 0);
            for sample in 0..=20 {
                let started = Instant::now();
                let (status, value, no_store) = send(
                    &router,
                    request(
                        Method::POST,
                        "/api/me/statistics/usage",
                        Some(&users[0]),
                        Some(payload.clone()),
                    ),
                )
                .await;
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                assert_eq!(status, StatusCode::OK, "{value}");
                assert!(no_store);
                check_usage(&value, &data, 0, preset, Default::default());
                assert!(ms < 3000.0, "production pages {preset:?}/{offset}: {ms}ms");
                assert_eq!(value["data"]["physical"]["limit"], 20);
                assert_eq!(value["data"]["physical"]["offset"], offset);
                assert_eq!(value["data"]["logical"]["limit"], 2);
                assert_eq!(value["data"]["logical"]["offset"], 2);
                if sample == 0 {
                    cold = ms;
                    before_hot = state
                        .statistics_metrics_for_test()
                        .statistics_query_test_counts();
                } else {
                    times.push(ms)
                }
            }
            let after_hot = state
                .statistics_metrics_for_test()
                .statistics_query_test_counts();
            assert_eq!(
                (after_hot.0 - before_hot.0)
                    + (after_hot.1 - before_hot.1)
                    + (after_hot.2 - before_hot.2),
                20
            );
            times.sort_by(f64::total_cmp);
            println!(
                "{}",
                json!({"backend":backend.name(),"case":format!("{preset:?}/dual-pagination-{offset}"),"cache":"production-shared-cache","cache_hits":after_hot.0-before_hot.0,"coalesced_waiters":after_hot.1-before_hot.1,"backend_reads":after_hot.2-before_hot.2,"cold_ms":cold,"p50_ms":times[9],"p95_ms":times[18],"max_ms":times[19],"samples_ms":times})
            );
        }
        for kind in ["PHYSICAL", "LOGICAL", "API_KEY", "OPERATION"] {
            renew_measured_subject(&router, &mut users[0], &mut subject_issued).await;
            state
                .statistics_metrics_for_test()
                .clear_statistics_query_cache();
            let path = format!(
                "/api/me/statistics/context?preset={}&kind={kind}&limit=20&offset=1",
                serde_json::to_value(preset).unwrap().as_str().unwrap()
            );
            let mut times = Vec::new();
            let mut cold = 0.0;
            let mut before_hot = (0, 0, 0);
            for sample in 0..=20 {
                let started = Instant::now();
                let (status, value, no_store) =
                    send(&router, request(Method::GET, &path, Some(&users[0]), None)).await;
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                assert_eq!(status, StatusCode::OK, "{value}");
                assert!(no_store);
                check_context(&value, &data, preset, kind);
                assert!(ms < 3000.0, "production context {preset:?}/{kind}: {ms}ms");
                if sample == 0 {
                    cold = ms;
                    before_hot = state
                        .statistics_metrics_for_test()
                        .statistics_query_test_counts();
                } else {
                    times.push(ms)
                }
            }
            let after_hot = state
                .statistics_metrics_for_test()
                .statistics_query_test_counts();
            assert_eq!(
                (after_hot.0 - before_hot.0)
                    + (after_hot.1 - before_hot.1)
                    + (after_hot.2 - before_hot.2),
                20
            );
            times.sort_by(f64::total_cmp);
            println!(
                "{}",
                json!({"backend":backend.name(),"case":format!("{preset:?}/context-{kind}"),"cache":"production-shared-cache","cache_hits":after_hot.0-before_hot.0,"coalesced_waiters":after_hot.1-before_hot.1,"backend_reads":after_hot.2-before_hot.2,"cold_ms":cold,"p50_ms":times[9],"p95_ms":times[18],"max_ms":times[19],"samples_ms":times})
            );
        }
    }

    users[1] = login(&router, "pre1_capacity_1", USER_PASSWORD).await;
    let (status, other, _) = send(&router, request(Method::POST, "/api/me/statistics/usage", Some(&users[1]), Some(json!({"preset":"LAST_THIRTY_DAYS","physical_page":{"limit":100},"logical_page":{"limit":100}})))).await;
    assert_eq!(status, StatusCode::OK, "{other}");
    check_usage(
        &other,
        &data,
        1,
        SelfStatisticsPreset::LastThirtyDays,
        Default::default(),
    );
    assert_eq!(other["data"]["totals"]["wallet"]["currency"], "CNY");
    let financial = fixture::rebuild::financial_stamp(&database);
    renew_measured_subject(&router, &mut users[0], &mut subject_issued).await;
    let admin = login(&router, "admin", ADMIN_PASSWORD).await;
    mixed_budget(&router, &state, &admin, &users).await;
    // Exercise the existing Metrics owner under the million-row source. One
    // tick scans at most 500 sources and processes the existing bounded queue.
    state
        .statistics_metrics_for_test()
        .start_statistics_rebuild()
        .await
        .unwrap();
    let started = Instant::now();
    let tick = state
        .statistics_metrics_for_test()
        .tick_statistics_worker()
        .await;
    assert_eq!(tick.failed, 0, "{tick:?}");
    assert!(tick.processed + tick.skipped <= 5000);
    let projection = cyder_database::statistics::StatisticsRepository::projection_status(&database)
        .await
        .unwrap();
    assert_eq!(
        projection.cursor_request_record_id,
        Some(fixture::RECORD_BASE + 500)
    );
    assert_eq!(projection.rebuild_status, "RUNNING");
    assert_eq!(fixture::rebuild::financial_stamp(&database), financial);
    let (status, building, no_store) = send(
        &router,
        request(
            Method::POST,
            "/api/me/statistics/usage",
            Some(&users[0]),
            Some(json!({"preset":"LAST_THIRTY_DAYS"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{building}");
    assert!(no_store);
    assert_eq!(building["data"]["projection"]["coverage_complete"], false);
    assert!(building["data"]["totals"]["wallet"]["complete_debit_picos"].is_null());
    println!(
        "{}",
        json!({"backend":backend.name(),"metrics_worker":"existing-owner","scan_limit":500,"work_limit":5000,"processed":tick.processed,"skipped":tick.skipped,"tick_ms":started.elapsed().as_secs_f64()*1000.0,"financial_sources":"unchanged","full_rebuild_complete":false})
    );
    state.shutdown_persistence().await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "retired: million-scale verification is no longer required; explicitly skip (2026-10-04)"]
async fn statistics_capacity_sqlite_million_requests_and_shared_budget() {
    run(fixture::Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "retired: million-scale verification is no longer required; explicitly skip (2026-10-04)"]
async fn statistics_capacity_postgres17_million_requests_and_shared_budget() {
    run(fixture::Backend::Postgres).await;
}
