#![cfg(unix)]
//! Native production router + supervised owners + real loopback upstream/TLS.
//! Only the isolated database and the local test CA are fixture inputs.
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
    routing::post,
};
use cyder_api::{
    config::CONFIG, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::app_state::AppState,
};
use cyder_database::{
    DatabaseIoConfig, TestDatabase,
    operations::*,
    runtime::{DatabaseBackendKind, DatabaseRuntime},
    startup::StartupDatabaseConnection,
};
use cyder_domain::{credit::AccountCurrency, operations::*};
use serde_json::{Value, json};
use std::{
    fs,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tower::ServiceExt;

#[path = "fixtures/operations_smtp/mod.rs"]
mod smtp;
#[path = "fixtures/current_finance_snapshot.rs"]
mod snapshot;
#[path = "fixtures/operations_webhook/mod.rs"]
mod webhook;

const PASSWORD: &str = "Operations runtime integration administrator password 123";
const ORIGIN: &str = "http://127.0.0.1:29528";
const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const PG_NAME: &str = "cyder_pre1_operations_notifications_test";
fn request(method: Method, path: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let mut r = builder.body(body).unwrap();
    r.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
    r
}
async fn send(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(request(method.clone(), path, token, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("{method} {path} returned {status}: {error}")),
    )
}
async fn ok(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Value {
    let (status, body) = send(router, method, path, token, body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}
async fn approval(router: &Router, access: &str, scope: &str) -> Value {
    ok(
        router,
        Method::POST,
        "/api/auth/reauth",
        Some(access),
        Some(json!({"scope":scope,"method":"password","password":PASSWORD})),
    )
    .await["approval_ticket"]
        .clone()
}
async fn wait_for(mut condition: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}
fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    snapshot::rows(db, sql)[0].parse().unwrap()
}
fn count(db: &TestDatabase, table: &str) -> i64 {
    scalar(
        db,
        &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}"),
    )
}

struct Fixture {
    _root: tempfile::TempDir,
    db: TestDatabase,
    state: Arc<AppState>,
    router: Router,
    admin: String,
    manager: String,
    user: String,
    key: String,
    user_id: i64,
    model: String,
    upstream_hits: Arc<AtomicUsize>,
    upstream: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.upstream.abort();
    }
}
impl Fixture {
    async fn new(pg: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let cfg = data.join("config");
        fs::create_dir_all(&cfg).unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&cfg, fs::Permissions::from_mode(0o700)).unwrap();
        let db = if pg {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL")
                .expect("explicit dedicated PG17 URL required");
            let parsed = url::Url::parse(&url).unwrap();
            assert_eq!(parsed.host_str(), Some("127.0.0.1"));
            assert_eq!(parsed.username(), "postgres");
            assert!(parsed.port().is_some());
            assert_eq!(parsed.path(), format!("/{PG_NAME}"));
            assert!(parsed.query().is_none());
            TestDatabase::reset_dedicated_postgres17_schema(&url, PG_NAME, "postgres");
            TestDatabase::new_postgres(&url).await
        } else {
            TestDatabase::new_sqlite_default("pre1_operations_runtime.sqlite").await
        };
        let generator = db.runtime().id_generator().clone();
        assert!(
            cyder_api::service::id_generator::install_process_id_generator(generator.clone())
                .is_ok()
        );
        let config = cfg.join("config.yaml");
        fs::write(&config,format!("host: 127.0.0.1\nport: 29528\njwt_secret: RUNTIME_TEST_JWT_SECRET_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nmanager_auth:\n  browser_origin: '{ORIGIN}'\nsecret_encryption:\n  encryption_key: '{KEY}'\nprometheus:\n  enabled: true\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\n",db.database_url(),root.path().join("artifacts").display())).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
        unsafe {
            std::env::set_var("CYDER_DATA_DIR", &data);
            std::env::set_var("CYDER_CONFIG_PATH", &config);
        }
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                db.database_url(),
                Duration::from_secs(5),
                &generator,
                AccountCurrency::Usd,
            )
            .unwrap(),
        );
        db.refresh_statistics_schema_boundary();
        use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
        let control = Fx::control(&db.runtime()).await.unwrap();
        Fx::toggle(
            &db.runtime(),
            control.pair(),
            false,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        let control = Fx::control(&db.runtime()).await.unwrap();
        Fx::manual(
            &db.runtime(),
            control.pair(),
            cyder_domain::fx::v2::FxFactCandidateV2::manual(
                cyder_domain::fx::FxRatio::try_new(7, 1).unwrap(),
                None,
            )
            .unwrap(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        let state = Arc::new(
            AppState::new(db.runtime(), generator)
                .await
                .with_operations_test_ca(smtp::CA),
        );
        let router = create_application_router(
            state.clone(),
            Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
        )
        .with_state(state.clone());
        let admin = ok(
            &router,
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":PASSWORD})),
        )
        .await["access_token"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut accounts = Vec::new();
        for username in ["runtimemanager", "runtimeuser"] {
            let ticket = approval(&router, &admin, "user_create").await;
            let created=ok(&router,Method::POST,"/api/admin/user",Some(&admin),Some(json!({"username":username,"nickname":username,"currency_code":"USD","opening_balance_micros":1000000,"approval_ticket":ticket}))).await;
            accounts.push(created);
        }
        let ticket = approval(&router, &admin, "user_role_change").await;
        ok(&router,Method::POST,&format!("/api/admin/user/{}/role",accounts[0]["user"]["id"]),Some(&admin),Some(json!({"role":"manager","expected_revision":accounts[0]["user"]["revision"],"expected_credential_revision":accounts[0]["user"]["credential_revision"],"approval_ticket":ticket}))).await;
        let mut tokens = Vec::new();
        for (index, username) in ["runtimemanager", "runtimeuser"].into_iter().enumerate() {
            tokens.push(
                ok(
                    &router,
                    Method::POST,
                    "/api/auth/login/password",
                    None,
                    Some(json!({"username":username,"password":accounts[index]["password"]})),
                )
                .await["access_token"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            );
        }
        let manager = tokens[0].clone();
        let user = tokens[1].clone();
        let user_id = accounts[1]["user"]["id"].as_i64().unwrap();
        let group=ok(&router,Method::POST,"/api/admin/user-groups",Some(&admin),Some(json!({"name":"Runtime fixture model access","default_action":"ALLOW","rules":[],"is_enabled":true}))).await;
        let membership = ok(
            &router,
            Method::GET,
            &format!("/api/admin/user/{user_id}/groups"),
            Some(&admin),
            None,
        )
        .await;
        ok(
            &router,
            Method::PATCH,
            &format!("/api/admin/user/{user_id}/groups"),
            Some(&admin),
            Some(json!({"add_group_ids":[group["state"]["id"]],"remove_group_ids":[]})),
        )
        .await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let upstream_hits = Arc::new(AtomicUsize::new(0));
        let hits = upstream_hits.clone();
        let upstream_router=Router::new().route("/v1/chat/completions",post(move |Json(input):Json<Value>|{let hits=hits.clone();async move{hits.fetch_add(1,Ordering::SeqCst);Json(json!({"id":"chatcmpl-runtime","object":"chat.completion","created":1,"model":input["model"],"choices":[{"index":0,"message":{"role":"assistant","content":"runtime synthetic completion"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3,"prompt_tokens_details":{"cached_tokens":0}}}))}}));
        let upstream =
            tokio::spawn(async move { axum::serve(listener, upstream_router).await.unwrap() });
        let provider=ok(&router,Method::POST,"/api/admin/provider",Some(&manager),Some(json!({"name":"Runtime Provider","provider_key":"runtime-provider","is_enabled":true,"channel_type":"OPENAI","credential_selection_mode":"QUEUE","channel_config":{"channel_type":"OPENAI","config":{"base_url_override":format!("http://127.0.0.1:{port}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}}))).await;
        ok(
            &router,
            Method::POST,
            &format!("/api/admin/provider/{}/credentials", provider["id"]),
            Some(&manager),
            Some(json!({"api_key":"synthetic-runtime-upstream-key"})),
        )
        .await;
        let token_key = |direction: &str, cache: &str| json!({"measure":"TOKEN","direction":direction,"modality":"TEXT","cache":cache,"purpose":"STANDARD","scope":"COMPONENT"});
        let card=ok(&router,Method::POST,"/api/admin/rate-card",Some(&admin),Some(json!({"name":"Runtime token price","scene":"CONVERSATION","currency_code":"USD","effective_from":chrono::Utc::now().timestamp_millis()+1000,"pricing_schema_version":5,"schedule_id":null,"pricing":{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{"selector":{"kind":"USAGE","key":token_key("INPUT","UNCACHED")},"unit_price":{"mode":"FLAT","amount_picos":"1000000000000000"},"charge_trigger":null},{"selector":{"kind":"USAGE","key":token_key("OUTPUT","NOT_APPLICABLE")},"unit_price":{"mode":"FLAT","amount_picos":"1000000000000000"},"charge_trigger":null}]},"tiers":[]},"scheduled":null}}))).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        ok(&router,Method::POST,"/api/admin/model",Some(&manager),Some(json!({"provider_id":provider["id"],"public_name":"runtime-model","upstream_model_name":"synthetic-runtime-model","capabilities":["CONVERSATION"],"is_enabled":true,"direct_access_enabled":true,"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"WALLET_AND_COST","rate_card_id":card["id"]}]}))).await;
        let key = ok(
            &router,
            Method::POST,
            "/api/me/keys",
            Some(&user),
            Some(json!({"name":"Runtime owned Key"})),
        )
        .await["api_key"]
            .as_str()
            .unwrap()
            .to_owned();
        Self {
            _root: root,
            db,
            state,
            router,
            admin,
            manager,
            user,
            key,
            user_id,
            model: "runtime-provider/runtime-model".into(),
            upstream_hits,
            upstream,
        }
    }
    async fn proxy(&self, expected: usize) {
        let work = send(
            &self.router,
            Method::POST,
            "/ai/chat/completions",
            Some(&self.key),
            Some(
                json!({"model":self.model,"messages":[{"role":"user","content":"finite runtime fixture"}]}),
            ),
        );
        let (status, body) = tokio::time::timeout(Duration::from_secs(5), work)
            .await
            .expect("proxy must not await an external notification");
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["choices"][0]["message"]["content"],
            "runtime synthetic completion"
        );
        self.assert_proxy_facts(expected).await;
    }
    async fn proxy_batch(&self, expected: usize) -> Value {
        let start = std::time::Instant::now();
        let mut jobs = tokio::task::JoinSet::new();
        for _ in 0..4 {
            let router = self.router.clone();
            let key = self.key.clone();
            let model = self.model.clone();
            jobs.spawn(async move {
                let started = std::time::Instant::now();
                let (status, body) = send(&router, Method::POST, "/ai/chat/completions", Some(&key), Some(json!({"model":model,"messages":[{"role":"user","content":"finite concurrent resource fixture"}]}))).await;
                assert_eq!(status, StatusCode::OK, "{body}");
                assert_eq!(body["choices"][0]["message"]["content"], "runtime synthetic completion");
                started.elapsed().as_secs_f64() * 1000.0
            });
        }
        let mut latencies = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(result) = jobs.join_next().await {
                latencies.push(result.unwrap());
            }
        })
        .await
        .expect("the finite proxy batch must not await notifications or statistics");
        let seconds = start.elapsed().as_secs_f64();
        latencies.sort_by(f64::total_cmp);
        self.assert_proxy_facts(expected).await;
        let memory = fs::read_to_string("/proc/self/status").unwrap();
        let rss = |name: &str| {
            memory
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        json!({"requests":4,"concurrency":4,"seconds":seconds,"throughput_per_second":4.0/seconds,"latencies_ms":latencies,"rss_kib":rss("VmRSS:"),"process_high_water_rss_kib":rss("VmHWM:")})
    }
    async fn assert_proxy_facts(&self, expected: usize) {
        wait_for(async || count(&self.db, "request_record") == expected as i64).await;
        wait_for(async ||scalar(&self.db,"SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE kind='COST_DEBIT'")==expected as i64).await;
        assert_eq!(
            scalar(
                &self.db,
                "SELECT CAST(SUM(amount_picos) AS TEXT) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
            ),
            -3000000000 * (expected as i64)
        );
        assert_eq!(
            scalar(
                &self.db,
                &format!(
                    "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_account WHERE user_id={}",
                    self.user_id
                )
            ),
            1000000000000 - 3000000000 * (expected as i64)
        );
        assert_eq!(self.upstream_hits.load(Ordering::SeqCst), expected);
        assert_eq!(
            scalar(
                &self.db,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE user_id={}",
                    self.user_id
                )
            ),
            expected as i64
        );
    }
    async fn assert_personal_records(&self, expected: usize) {
        let own = ok(
            &self.router,
            Method::GET,
            "/api/me/request-records",
            Some(&self.user),
            None,
        )
        .await;
        assert_eq!(own["total"], expected);
    }
    async fn configure(
        &self,
        revision: i64,
        web: &webhook::Receiver,
        smtp_port: Option<u16>,
    ) -> Value {
        ok(&self.router,Method::PUT,"/api/admin/operations/settings",Some(&self.admin),Some(json!({"expected_revision":revision,"webhook_enabled":true,"rules":[],"webhook_url":{"action":"REPLACE","value":web.url()},"webhook_signing_key":{"action":"REPLACE","value":"PRIVATE_RUNTIME_SIGNING_KEY_01234567890123456789"},"smtp":smtp_port.map(|port|json!({"enabled":true,"host":"127.0.0.1","port":port,"security":"SMTPS","sender":"ops@example.invalid","recipients":["runtime@example.invalid"]})),"smtp_username":if smtp_port.is_some(){json!({"action":"REPLACE","value":"synthetic-relay-user"})}else{json!({"action":"CLEAR"})},"smtp_password":if smtp_port.is_some(){json!({"action":"REPLACE","value":"synthetic-relay-password"})}else{json!({"action":"CLEAR"})}}))).await
    }
    async fn test(&self, revision: i64, sequence: &str) -> (StatusCode, Value) {
        send(
            &self.router,
            Method::POST,
            "/api/admin/operations/settings/test",
            Some(&self.admin),
            Some(json!({"expected_revision":revision,"request_id":sequence})),
        )
        .await
    }
}

#[tokio::test]
async fn sqlite_native_operations_faults_are_isolated_from_proxy_wallet_and_evidence() {
    run(false).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_native_operations_faults_are_isolated_from_proxy_wallet_and_evidence() {
    run(true).await;
}

async fn run(pg: bool) {
    let f = Fixture::new(pg).await;
    f.state.start_background_workers().await.unwrap();
    let baseline = f.proxy_batch(4).await;
    let web = webhook::Receiver::start(true).await;
    let mut behavior = smtp::Behavior::accepted(smtp::Security::Smtps);
    behavior.final_status = 550;
    let relay = smtp::start(behavior).await;
    f.configure(1, &web, Some(relay.port)).await;
    for access in [&f.manager, &f.user] {
        assert_eq!(
            send(
                &f.router,
                Method::POST,
                "/api/admin/operations/settings/test",
                Some(access),
                Some(json!({"expected_revision":2,"request_id":"3000"}))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let metrics = f
        .router
        .clone()
        .oneshot(request(Method::GET, "/metrics", None, None))
        .await
        .unwrap();
    assert_eq!(metrics.status(), StatusCode::OK);
    let text = String::from_utf8(
        to_bytes(metrics.into_body(), 128 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("cyder_api_supervised_task_state{"))
            .count(),
        12
    );
    let (status, test) = f.test(2, "3001").await;
    assert_eq!(status, StatusCode::OK, "{test}");
    let ids: Vec<String> = test["data"]["admissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["notification_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 2);
    wait_for(async || web.received.load(Ordering::SeqCst) == 1).await;
    wait_for(async ||snapshot::rows(&f.db,&format!("SELECT state AS value FROM operations_notification_outbox WHERE id IN({}) AND state='FAILED'",ids.join(","))).len()==1).await;
    assert_eq!(relay.observed.lock().unwrap().tls_handshakes, 1);
    assert_eq!(relay.observed.lock().unwrap().messages.len(), 1);
    f.proxy(5).await;
    assert_eq!(
        web.completed.load(Ordering::SeqCst),
        0,
        "proxy completed while the receiver still holds its real TLS response"
    );
    // Notification-only storage failure cannot poison source/financial writers.
    let reject = match f.db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER runtime_notification_fault BEFORE INSERT ON operations_notification_admission BEGIN SELECT RAISE(ABORT,'isolated notification failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION runtime_notification_fault() RETURNS trigger LANGUAGE plpgsql AS $body$ BEGIN RAISE EXCEPTION 'isolated notification failure'; END $body$; CREATE TRIGGER runtime_notification_fault BEFORE INSERT ON operations_notification_admission FOR EACH ROW EXECUTE FUNCTION runtime_notification_fault();"
        }
    };
    f.db.execute_batch(reject).await.unwrap();
    let (status, body) = f.test(2, "3002").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    f.proxy(6).await;
    // Personal HTTP reads share the two query slots. Verify them before the
    // controlled saturation; proxy throughput covers only durable business work.
    f.assert_personal_records(6).await;
    let drop = match f.db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER runtime_notification_fault;",
        DatabaseBackendKind::Postgres => {
            "DROP TRIGGER runtime_notification_fault ON operations_notification_admission; DROP FUNCTION runtime_notification_fault();"
        }
    };
    f.db.execute_batch(drop).await.unwrap();
    seed_full_queue(&f).await;
    let (status, full) = f.test(2, "3003").await;
    assert_eq!(status, StatusCode::CONFLICT, "{full}");
    assert_eq!(full["symbol"], "NOTIFICATION_NOT_ADMITTED");
    assert!(
        full["data"]["admissions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["reason"] == "BACKPRESSURE")
    );
    let metrics = f.state.statistics_metrics_for_test();
    let gate = cyder_api::service::metrics::QueryReadTestGate::new();
    metrics.set_statistics_query_test_gate(Some(Arc::clone(&gate)));
    let mut statistics = Vec::new();
    for index in 0..20 {
        let router = f.router.clone();
        let access = if index % 2 == 0 {
            f.manager.clone()
        } else {
            f.user.clone()
        };
        let path = if index % 2 == 0 {
            "/api/admin/statistics/usage"
        } else {
            "/api/me/statistics/usage"
        };
        let body = if index % 2 == 0 {
            json!({"range":{"start_ms":0,"end_ms":300000},"view":if index%4==0 {"REQUEST"} else {"COMPONENT"},"model_page":{"offset":index}})
        } else {
            json!({"preset":"LAST_THIRTY_DAYS","physical_page":{"offset":index}})
        };
        statistics.push(tokio::spawn(async move {
            send(&router, Method::POST, path, Some(&access), Some(body)).await
        }));
    }
    wait_for(async || metrics.statistics_query_test_snapshot() == (20, 2)).await;
    assert_eq!(gate.entered(), 2);
    assert_eq!(
        OperationsRepository::queue(&f.db.runtime())
            .await
            .unwrap()
            .pending,
        10000
    );
    // The actual durable CAS write runs alongside proxy work, two occupied
    // statistics slots and eighteen queued readers, while TLS delivery waits.
    let (loaded, _) = tokio::join!(f.proxy_batch(10), f.configure(2, &web, None));
    assert_eq!(web.completed.load(Ordering::SeqCst), 0);
    metrics.close_statistics_reads_for_test();
    for reader in statistics {
        gate.release();
        let (status, body) = tokio::time::timeout(Duration::from_secs(5), reader)
            .await
            .unwrap()
            .unwrap();
        assert!(
            [
                StatusCode::OK,
                StatusCode::INTERNAL_SERVER_ERROR,
                StatusCode::SERVICE_UNAVAILABLE
            ]
            .contains(&status),
            "{status}: {body}"
        );
    }
    metrics.set_statistics_query_test_gate(None);
    wait_for(async || metrics.statistics_query_test_snapshot() == (0, 0)).await;
    assert_eq!(
        gate.entered(),
        2,
        "closed read admission stops every queued initializer"
    );
    println!(
        "{}",
        json!({"resource_regression":true,"backend":if pg {"postgres17"} else {"sqlite"},"baseline_without_operations_load":baseline,"notification_and_statistics_load":loaded,"notification_pending_at_start":10000,"statistics_callers":20,"statistics_slots_observed":2,"closed_queued_completed":true,"query_results_reused":false,"million_scale_validation":"SKIPPED_NOT_REQUIRED"})
    );
    // A settings CAS supersedes the 9999 future jobs without retargeting the
    // already claimed TLS request. Its historical acceptance remains revision 2.
    web.allow();
    wait_for(async || web.completed.load(Ordering::SeqCst) == 1).await;
    wait_for(async || {
        OperationsRepository::queue(&f.db.runtime())
            .await
            .unwrap()
            .pending
            == 0
    })
    .await;
    let deliveries = ok(
        &f.router,
        Method::GET,
        "/api/admin/operations/deliveries?limit=100",
        Some(&f.manager),
        None,
    )
    .await;
    assert!(!deliveries["items"].as_array().unwrap().is_empty());
    assert!(!deliveries.to_string().contains("PRIVATE_RUNTIME"));
    assert!(!deliveries.to_string().contains("runtime@example.invalid"));
    let smtp_id = ids
        .iter()
        .find(|id| {
            snapshot::rows(
                &f.db,
                &format!("SELECT state AS value FROM operations_notification_outbox WHERE id={id}"),
            ) == ["FAILED"]
        })
        .unwrap();
    let detail = ok(
        &f.router,
        Method::GET,
        &format!("/api/admin/operations/deliveries/{smtp_id}"),
        Some(&f.manager),
        None,
    )
    .await;
    assert_eq!(detail["attempts"][0]["result"]["smtp_status"], 550);
    assert_eq!(detail["last_outcome"], "PERMANENT_FAILURE");
    let web_id = ids.iter().find(|id| *id != smtp_id).unwrap();
    assert_eq!(web.records.lock().unwrap()[0]["notification_id"], *web_id);
    assert_eq!(web.records.lock().unwrap()[0]["settings_revision"], 2);
    f.proxy(11).await;
    // A real admitted request reaches the TLS receiver, but its response is
    // lost by shutting down the first AppState while its sender still owns I/O.
    web.blocked.store(true, Ordering::Release);
    let (status, restart_receipt) = f.test(3, "3005").await;
    assert_eq!(status, StatusCode::OK, "{restart_receipt}");
    let restart_id = NotificationId::new(
        restart_receipt["data"]["admissions"][0]["notification_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
    )
    .unwrap();
    wait_for(async || web.received.load(Ordering::SeqCst) == 2).await;
    assert_eq!(web.completed.load(Ordering::SeqCst), 1);
    let financial = snapshot::finance(&f.db);
    f.state.notify_external_shutdown();
    assert_eq!(
        send(
            &f.router,
            Method::POST,
            "/api/admin/operations/settings/test",
            Some(&f.admin),
            Some(json!({"expected_revision":3,"request_id":"3004"}))
        )
        .await
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    f.state.shutdown_persistence().await;
    assert_eq!(f.db.runtime().snapshot().active, 0);
    let runtime = Arc::new(
        DatabaseRuntime::connect(
            f.db.database_url(),
            4,
            DatabaseIoConfig::default(),
            f.db.runtime().id_generator().clone(),
        )
        .await
        .unwrap(),
    );
    web.allow();
    let second = Arc::new(
        AppState::new(runtime.clone(), runtime.id_generator().clone())
            .await
            .with_operations_test_ca(smtp::CA),
    );
    second.start_background_workers().await.unwrap();
    // Production policy waits for the actual 15-second lease and then its
    // fixed 60-second first backoff. Keep that policy intact in this joint gate.
    tokio::time::timeout(Duration::from_secs(95), async {
        loop {
            if OperationsRepository::job(&runtime, restart_id)
                .await
                .unwrap()
                .state()
                == DeliveryState::Accepted
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the actual abandoned lease and 60-second backoff must finish under the new owner");
    assert_eq!(web.received.load(Ordering::SeqCst), 3);
    let records = web.records.lock().unwrap().clone();
    assert_eq!(records[1]["notification_id"], restart_id.get().to_string());
    assert_eq!(records[2]["notification_id"], records[1]["notification_id"]);
    assert_ne!(records[2]["attempt_id"], records[1]["attempt_id"]);
    let attempts = OperationsRepository::attempts(&runtime, restart_id)
        .await
        .unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(
        attempts[0].result.unwrap().outcome,
        DeliveryOutcome::Unknown
    );
    assert_eq!(
        attempts[1].result.unwrap().outcome,
        DeliveryOutcome::Accepted
    );
    assert_eq!(snapshot::finance(&f.db), financial);
    second.shutdown_persistence().await;
    assert_eq!(runtime.snapshot().active, 0);
}

async fn seed_full_queue(f: &Fixture) {
    let pending = OperationsRepository::queue(&f.db.runtime())
        .await
        .unwrap()
        .pending;
    let needed = 10000 - pending;
    assert!(needed > 0);
    let now = chrono::Utc::now().timestamp_millis();
    let id = 1000001;
    let key = NotificationDedupKey {
        subject: NotificationSubject::Test {},
        phase: NotificationPhase::Test,
        destination: NotificationDestination::Webhook {},
        settings_revision: SettingsRevision::new(2).unwrap(),
        sequence: NotificationSequence::new(2000001).unwrap(),
    };
    let job = DeliveryJob::new(NotificationId::new(id).unwrap(), key, now).unwrap();
    let mut payload = serde_json::to_value(job).unwrap();
    payload["next_attempt_ms"] = json!(now + 3600000);
    let payload = payload.to_string();
    let numbers = match f.db.backend() {
        DatabaseBackendKind::Sqlite => format!(
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<{needed})"
        ),
        DatabaseBackendKind::Postgres => {
            format!("WITH seq(n) AS (SELECT generate_series(1,{needed}))")
        }
    };
    f.db.execute_batch(format!("{numbers} INSERT INTO operations_notification_admission(id,event_id,event_version,phase,notice_sequence,settings_revision,destination_key,decision,occurred_at) SELECT 1000000+n,NULL,NULL,'TEST',2000000+n,2,'{{\"type\":\"WEBHOOK\"}}','QUEUED',{now} FROM seq;")).await.unwrap();
    f.db.execute_batch(format!("{numbers} INSERT INTO operations_notification_outbox(id,event_id,settings_revision,state,created_at,expires_at,next_attempt_at,job_payload) SELECT 1000000+n,NULL,2,'PENDING',{now},{},{},replace(replace('{payload}','\"id\":1000001','\"id\":'||CAST(1000000+n AS TEXT)),'\"sequence\":2000001','\"sequence\":'||CAST(2000000+n AS TEXT)) FROM seq; UPDATE operations_notification_gate SET pending_count=10000 WHERE id=1;",now+86400000,now+3600000)).await.unwrap();
    assert_eq!(
        OperationsRepository::queue(&f.db.runtime())
            .await
            .unwrap()
            .pending,
        10000
    );
}
