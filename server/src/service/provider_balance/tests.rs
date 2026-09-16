use std::{
    collections::BTreeMap,
    io::Write as _,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use chrono::Utc;
use flate2::{Compression, write::GzEncoder};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::{Notify, oneshot},
    task::{JoinHandle, JoinSet},
    time::{Instant, sleep, timeout},
};

use super::*;
use crate::service::{
    admin::provider::{CreateProviderCredentialInput, ProviderUpdateInput, ProviderUpsertInput},
    app_state::{AppState, create_test_app_state},
    lifecycle::ShutdownCause,
};
use crate::{
    config::ClientIdentityConfig, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver,
};
use cyder_database::{
    TestDatabase,
    api_key::{
        ApiKeyDetailWithSecret, ApiKeyRepository, CreateApiKeyCreditAccountPayload,
        CreateApiKeyPayload,
    },
    api_key_rollup::ApiKeyQuotaRollupRepository,
    credit_account::{ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT, CreditAccountRepository},
    request_record::{RequestRecordListQuery, RequestRecordRepository},
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    credit::AccountCurrency,
    enums::{Action, ProviderApiKeyMode},
    provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig},
};

struct TestApplicationServer {
    base_url: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl TestApplicationServer {
    async fn start(app_state: Arc<AppState>, base_path: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = create_application_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
            base_path,
        )
        .with_state(app_state);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    async fn stop(mut self) {
        let _ = self.shutdown.take().unwrap().send(());
        timeout(Duration::from_secs(5), &mut self.task)
            .await
            .expect("test application should stop before the deadline")
            .expect("test application task should join");
    }
}

fn account_key_payload(name: &str) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: Some("Provider balance closed-loop fixture".to_string()),
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: Some(1),
        max_concurrent_requests: Some(1),
        quota_daily_requests: Some(1),
        quota_daily_tokens: Some(1),
        quota_monthly_tokens: Some(1),
        acl_rules: None,
        credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
            AccountCurrency::Cny,
        ),
    }
}

async fn create_account_key(database: &TestDatabase, name: &str) -> ApiKeyDetailWithSecret {
    ApiKeyRepository::create_test_aggregate(database.runtime().as_ref(), &account_key_payload(name))
        .await
        .unwrap()
}

#[derive(Default)]
struct MockStats {
    accepted: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
    changed: Notify,
}

impl MockStats {
    fn begin(&self) {
        self.accepted.fetch_add(1, Ordering::SeqCst);
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        self.changed.notify_waiters();
    }

    fn finish(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
        self.changed.notify_waiters();
    }

    async fn wait_for_accepted(&self, expected: usize) {
        timeout(Duration::from_secs(5), async {
            loop {
                let changed = self.changed.notified();
                if self.accepted.load(Ordering::SeqCst) >= expected {
                    return;
                }
                changed.await;
            }
        })
        .await
        .expect("mock server should receive the expected requests");
    }
}

struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    content_length: Option<usize>,
    before_headers: Duration,
    body_split: Option<(usize, Duration)>,
}

impl MockResponse {
    fn json(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.into(),
            content_length: None,
            before_headers: Duration::ZERO,
            body_split: None,
        }
    }
}

async fn start_mock_server(
    expected_connections: Option<usize>,
    responder: Arc<dyn Fn(&str) -> MockResponse + Send + Sync>,
) -> (String, Arc<MockStats>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let stats = Arc::new(MockStats::default());
    let task_stats = Arc::clone(&stats);
    let task = tokio::spawn(async move {
        let mut handlers = JoinSet::new();
        let mut accepted = 0_usize;
        loop {
            if expected_connections.is_some_and(|expected| accepted >= expected) {
                break;
            }
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            accepted += 1;
            let stats = Arc::clone(&task_stats);
            let responder = Arc::clone(&responder);
            handlers.spawn(async move {
                stats.begin();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 2_048];
                while request.len() < 16 * 1_024 {
                    match socket.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            request.extend_from_slice(&buffer[..read]);
                            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                break;
                            }
                        }
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let response = responder(&request);
                sleep(response.before_headers).await;
                let reason = match response.status {
                    200 => "OK",
                    302 => "Found",
                    401 => "Unauthorized",
                    _ => "Fixture",
                };
                let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason);
                for (name, value) in &response.headers {
                    head.push_str(name);
                    head.push_str(": ");
                    head.push_str(value);
                    head.push_str("\r\n");
                }
                head.push_str(&format!(
                    "Content-Length: {}\r\nConnection: close\r\n\r\n",
                    response.content_length.unwrap_or(response.body.len())
                ));
                if socket.write_all(head.as_bytes()).await.is_ok() {
                    if let Some((split, delay)) = response.body_split {
                        let split = split.min(response.body.len());
                        let _ = socket.write_all(&response.body[..split]).await;
                        sleep(delay).await;
                        let _ = socket.write_all(&response.body[split..]).await;
                    } else {
                        let _ = socket.write_all(&response.body).await;
                    }
                }
                stats.finish();
            });
        }
        while handlers.join_next().await.is_some() {}
    });
    (format!("http://{address}"), stats, task)
}

async fn seed_provider(
    app_state: &Arc<AppState>,
    ordinal: usize,
    url: String,
    expression: &str,
    auth_type: ProviderBalanceAuthType,
    use_proxy: bool,
    secrets: &[String],
) -> i64 {
    let created = app_state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: format!("Balance Provider {ordinal:02}"),
            key: format!("balance-provider-{ordinal:02}"),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();
    let configured = app_state
        .admin()
        .provider
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: created.revision,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(ProviderBalanceQueryConfig {
                    url,
                    auth_type,
                    currency: CurrencyCode::parse("USD").unwrap(),
                    use_proxy,
                    expression: expression.to_string(),
                })),
            },
        )
        .await
        .unwrap();
    assert_eq!(configured.revision, 1);
    for (index, secret) in secrets.iter().enumerate() {
        app_state
            .admin()
            .provider
            .create_provider_credential(
                created.id,
                CreateProviderCredentialInput {
                    api_key: secret.clone(),
                    description: Some(format!("credential {index:02}")),
                },
            )
            .await
            .unwrap();
    }
    created.id
}

fn item_by_provider(
    batch: &ProviderBalanceBatchResult,
    provider_id: i64,
) -> &ProviderBalanceItemResult {
    batch
        .items
        .iter()
        .find(|item| item.provider_id == provider_id)
        .unwrap()
}

fn only_error(item: &ProviderBalanceItemResult) -> ProviderBalanceQueryErrorCode {
    assert_eq!(item.keys.len(), 1);
    item.keys[0].error.as_ref().unwrap().code
}

#[tokio::test]
async fn two_batches_share_sixteen_permits_and_queue_time_is_not_a_batch_timeout() {
    let responder = Arc::new(|request: &str| {
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer concurrent-")
        );
        let mut response = MockResponse::json(200, br#"{"balance":1}"#.to_vec());
        response.before_headers = Duration::from_millis(2_100);
        response
    });
    let (base_url, stats, server) = start_mock_server(Some(34), responder).await;
    let database = TestDatabase::new_sqlite_default("provider-balance-concurrency.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let secrets = (0..17)
        .map(|index| format!("concurrent-{index:02}"))
        .collect::<Vec<_>>();
    seed_provider(
        &app_state,
        1,
        format!("{base_url}/balance"),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        &secrets,
    )
    .await;

    let started = Instant::now();
    let (first, second) = tokio::join!(
        app_state.provider_balance().query_all(&app_state),
        app_state.provider_balance().query_all(&app_state)
    );
    let elapsed = started.elapsed();
    let first = first.unwrap();
    let second = second.unwrap();
    for batch in [&first, &second] {
        assert_eq!(batch.items.len(), 1);
        assert_eq!(batch.items[0].status, ProviderBalanceQueryStatus::Success);
        assert_eq!(batch.items[0].balance.as_deref(), Some("17"));
        assert_eq!(batch.items[0].success_count, 17);
        assert_eq!(batch.items[0].failure_count, 0);
        assert!(
            batch.items[0]
                .keys
                .iter()
                .all(|key| key.duration_ms >= 2_000 && key.duration_ms < 5_000)
        );
    }
    server.await.unwrap();
    assert_eq!(stats.accepted.load(Ordering::SeqCst), 34);
    assert_eq!(stats.peak.load(Ordering::SeqCst), 16);
    assert!(elapsed >= Duration::from_secs(6));
    assert_eq!(app_state.provider_balance().available_permits(), 16);
}

#[tokio::test]
async fn query_results_preserve_partial_zero_overflow_and_safe_failure_classes() {
    let decoded = {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(
                serde_json::json!({"balance": 1, "padding": "x".repeat(70_000)})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        encoder.finish().unwrap()
    };
    let responder = Arc::new(move |request: &str| {
        let path = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap();
        let lower = request.to_ascii_lowercase();
        match path {
            "/partial" if lower.contains("authorization: bearer partial-0") => {
                MockResponse::json(200, br#"{"balance":10}"#.to_vec())
            }
            "/partial" if lower.contains("authorization: bearer partial-1") => {
                MockResponse::json(200, br#"{"balance":20}"#.to_vec())
            }
            "/partial" => MockResponse::json(401, br#"{"error":"denied"}"#.to_vec()),
            "/zero" => MockResponse::json(200, br#"{"balance":0}"#.to_vec()),
            "/overflow" => MockResponse::json(
                200,
                br#"{"balance":"79228162514264337593543950335"}"#.to_vec(),
            ),
            "/invalid-json" => MockResponse::json(200, b"not-json".to_vec()),
            "/expression" => MockResponse::json(200, br#"{"other":1}"#.to_vec()),
            "/raw-large" => {
                let mut response = MockResponse::json(200, Vec::new());
                response.content_length = Some(PROVIDER_BALANCE_BODY_LIMIT_BYTES + 1);
                response
            }
            "/decoded-large" => {
                let mut response = MockResponse::json(200, decoded.clone());
                response
                    .headers
                    .push(("Content-Encoding".to_string(), "gzip".to_string()));
                response
            }
            "/encoding" => {
                let mut response = MockResponse::json(200, br#"{"balance":1}"#.to_vec());
                response
                    .headers
                    .push(("Content-Encoding".to_string(), "br".to_string()));
                response
            }
            "/redirect" => {
                let mut response = MockResponse::json(302, Vec::new());
                response
                    .headers
                    .push(("Location".to_string(), "/must-not-follow".to_string()));
                response
            }
            "/slow-header" => {
                let mut response = MockResponse::json(200, br#"{"balance":1}"#.to_vec());
                response.before_headers = Duration::from_millis(400);
                response
            }
            "/slow-body" => {
                let mut response = MockResponse::json(200, br#"{"balance":1}"#.to_vec());
                response.body_split = Some((1, Duration::from_millis(400)));
                response
            }
            _ => panic!("unexpected request path {path}"),
        }
    });
    let (base_url, stats, server) = start_mock_server(Some(14), responder).await;
    let database = TestDatabase::new_sqlite_default("provider-balance-results.sqlite").await;
    let app_state = create_test_app_state(database).await;
    let mut providers = BTreeMap::new();
    providers.insert(
        "partial",
        seed_provider(
            &app_state,
            1,
            format!("{base_url}/partial"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::BearerApiKey,
            false,
            &["partial-0".into(), "partial-1".into(), "partial-2".into()],
        )
        .await,
    );
    providers.insert(
        "zero",
        seed_provider(
            &app_state,
            2,
            format!("{base_url}/zero"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::BearerApiKey,
            false,
            &["zero".into()],
        )
        .await,
    );
    providers.insert(
        "overflow",
        seed_provider(
            &app_state,
            3,
            format!("{base_url}/overflow"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::BearerApiKey,
            false,
            &["overflow-0".into(), "overflow-1".into()],
        )
        .await,
    );
    for (ordinal, (name, path, expression)) in [
        (4, ("invalid", "/invalid-json", "num(\"/balance\")")),
        (5, ("expression", "/expression", "num(\"/balance\")")),
        (6, ("raw", "/raw-large", "num(\"/balance\")")),
        (7, ("decoded", "/decoded-large", "num(\"/balance\")")),
        (8, ("encoding", "/encoding", "num(\"/balance\")")),
        (9, ("redirect", "/redirect", "num(\"/balance\")")),
        (10, ("slow_header", "/slow-header", "num(\"/balance\")")),
        (11, ("slow_body", "/slow-body", "num(\"/balance\")")),
    ] {
        providers.insert(
            name,
            seed_provider(
                &app_state,
                ordinal,
                format!("{base_url}{path}"),
                expression,
                ProviderBalanceAuthType::BearerApiKey,
                false,
                &[format!("{name}-key")],
            )
            .await,
        );
    }
    providers.insert(
        "proxy",
        seed_provider(
            &app_state,
            12,
            format!("{base_url}/must-not-request-proxy"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::BearerApiKey,
            true,
            &["proxy-key".into()],
        )
        .await,
    );
    providers.insert(
        "vertex",
        seed_provider(
            &app_state,
            13,
            format!("{base_url}/must-not-request-vertex"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::VertexOauth,
            false,
            &["not-a-service-account".into()],
        )
        .await,
    );
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unavailable_address = unused.local_addr().unwrap();
    drop(unused);
    providers.insert(
        "connect",
        seed_provider(
            &app_state,
            14,
            format!("http://{unavailable_address}/connect"),
            "num(\"/balance\")",
            ProviderBalanceAuthType::BearerApiKey,
            false,
            &["connect-key".into()],
        )
        .await,
    );

    let service = ProviderBalanceService::with_limits(16, Duration::from_millis(150));
    let batch = service.query_all(&app_state).await.unwrap();
    server.await.unwrap();
    assert_eq!(stats.accepted.load(Ordering::SeqCst), 14);
    assert!(batch.completed_at >= batch.started_at);

    let partial = item_by_provider(&batch, providers["partial"]);
    assert_eq!(partial.status, ProviderBalanceQueryStatus::Partial);
    assert_eq!(partial.balance.as_deref(), Some("30"));
    assert_eq!((partial.success_count, partial.failure_count), (2, 1));
    assert_eq!(
        partial.keys[2].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::UpstreamHttpError
    );
    assert_eq!(
        partial.keys[2].error.as_ref().unwrap().http_status,
        Some(401)
    );

    let zero = item_by_provider(&batch, providers["zero"]);
    assert_eq!(zero.status, ProviderBalanceQueryStatus::Success);
    assert_eq!(zero.balance.as_deref(), Some("0"));

    let overflow = item_by_provider(&batch, providers["overflow"]);
    assert_eq!(overflow.status, ProviderBalanceQueryStatus::Failed);
    assert!(overflow.balance.is_none());
    assert_eq!((overflow.success_count, overflow.failure_count), (2, 0));
    assert_eq!(
        overflow.error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::SumOverflow
    );
    assert!(overflow.keys.iter().all(|key| key.balance.is_some()));

    for (name, code) in [
        ("invalid", ProviderBalanceQueryErrorCode::InvalidJson),
        ("expression", ProviderBalanceQueryErrorCode::ExpressionError),
        ("raw", ProviderBalanceQueryErrorCode::ResponseTooLarge),
        ("decoded", ProviderBalanceQueryErrorCode::ResponseTooLarge),
        (
            "encoding",
            ProviderBalanceQueryErrorCode::UnsupportedEncoding,
        ),
        ("redirect", ProviderBalanceQueryErrorCode::UpstreamHttpError),
        ("slow_header", ProviderBalanceQueryErrorCode::Timeout),
        ("slow_body", ProviderBalanceQueryErrorCode::Timeout),
        ("proxy", ProviderBalanceQueryErrorCode::ProxyNotConfigured),
        ("vertex", ProviderBalanceQueryErrorCode::AuthFailed),
        ("connect", ProviderBalanceQueryErrorCode::ConnectError),
    ] {
        let item = item_by_provider(&batch, providers[name]);
        assert_eq!(item.status, ProviderBalanceQueryStatus::Failed, "{name}");
        assert_eq!(only_error(item), code, "{name}");
        assert!(item.keys[0].balance.is_none());
    }
    assert_eq!(
        item_by_provider(&batch, providers["redirect"]).keys[0]
            .error
            .as_ref()
            .unwrap()
            .http_status,
        Some(302)
    );
    let serialized = serde_json::to_string(&batch).unwrap();
    for forbidden in [
        "partial-0",
        "not-a-service-account",
        "must-not-request-proxy",
        "credit/available",
        "denied",
    ] {
        assert!(!serialized.contains(forbidden));
    }
}

#[tokio::test]
async fn request_drop_and_shutdown_cancel_queued_and_inflight_work_and_release_permits() {
    let responder = Arc::new(|_: &str| {
        let mut response = MockResponse::json(200, br#"{"balance":1}"#.to_vec());
        response.before_headers = Duration::from_secs(10);
        response
    });
    let (base_url, stats, server) = start_mock_server(None, responder).await;
    let database = TestDatabase::new_sqlite_default("provider-balance-cancel.sqlite").await;
    let app_state = create_test_app_state(database).await;
    seed_provider(
        &app_state,
        1,
        format!("{base_url}/balance"),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        &["cancel-0".into(), "cancel-1".into()],
    )
    .await;
    let service = Arc::new(ProviderBalanceService::with_limits(
        1,
        Duration::from_secs(5),
    ));
    let query_state = Arc::clone(&app_state);
    let query_service = Arc::clone(&service);
    let request = tokio::spawn(async move { query_service.query_all(&query_state).await });
    stats.wait_for_accepted(1).await;
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    timeout(Duration::from_secs(1), async {
        while service.available_permits() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let accepted_after_drop = stats.accepted.load(Ordering::SeqCst);
    sleep(Duration::from_millis(100)).await;
    assert_eq!(stats.accepted.load(Ordering::SeqCst), accepted_after_drop);

    let shutdown_database =
        TestDatabase::new_sqlite_default("provider-balance-shutdown.sqlite").await;
    let shutdown_state = create_test_app_state(shutdown_database).await;
    let shutdown_secrets = (0..17)
        .map(|index| format!("shutdown-{index:02}"))
        .collect::<Vec<_>>();
    seed_provider(
        &shutdown_state,
        2,
        format!("{base_url}/shutdown"),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        &shutdown_secrets,
    )
    .await;
    let shutdown_query_state = Arc::clone(&shutdown_state);
    let shutdown_query = tokio::spawn(async move {
        shutdown_query_state
            .provider_balance()
            .query_all(&shutdown_query_state)
            .await
    });
    stats.wait_for_accepted(accepted_after_drop + 16).await;
    shutdown_state
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    let batch = timeout(Duration::from_secs(1), shutdown_query)
        .await
        .expect("shutdown should cancel the balance batch")
        .unwrap()
        .unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].status, ProviderBalanceQueryStatus::Failed);
    assert_eq!(batch.items[0].failure_count, 17);
    assert!(batch.items[0].keys.iter().all(|key| {
        key.error
            .as_ref()
            .is_some_and(|error| error.code == ProviderBalanceQueryErrorCode::Cancelled)
    }));
    assert_eq!(shutdown_state.provider_balance().available_permits(), 16);
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn empty_disabled_corrupt_restart_and_shutdown_preparation_boundaries_are_explicit() {
    let database = TestDatabase::new_sqlite_default("provider-balance-boundaries.sqlite").await;
    let app_state = create_test_app_state(database.clone()).await;
    let empty = app_state
        .provider_balance()
        .query_all(&app_state)
        .await
        .unwrap();
    assert!(empty.items.is_empty());

    let provider_id = seed_provider(
        &app_state,
        1,
        "http://127.0.0.1:9/must-not-send".to_string(),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        &["disabled-key".into()],
    )
    .await;
    let provider = app_state
        .admin()
        .provider
        .get_provider(provider_id)
        .await
        .unwrap();
    app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: provider.revision,
                name: provider.name.clone(),
                is_enabled: Some(false),
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert!(
        app_state
            .provider_balance()
            .query_all(&app_state)
            .await
            .unwrap()
            .items
            .is_empty()
    );

    let disabled = app_state
        .admin()
        .provider
        .get_provider(provider_id)
        .await
        .unwrap();
    app_state
        .admin()
        .provider
        .update_provider(
            provider_id,
            ProviderUpdateInput {
                expected_revision: disabled.revision,
                name: disabled.name.clone(),
                is_enabled: Some(true),
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();

    database
        .execute_unbounded_fixture_batch(&format!(
            "UPDATE provider SET balance_query_config_json = '{{' WHERE id = {provider_id};"
        ))
        .await;
    let corrupt = app_state.provider_balance().query_all(&app_state).await;
    assert_eq!(
        corrupt.unwrap_err(),
        ProviderBalanceServiceError::PreparationFailed
    );

    let restart_database =
        TestDatabase::new_sqlite_default("provider-balance-restart-required.sqlite").await;
    let restart_state = create_test_app_state(restart_database).await;
    restart_state
        .portable_config_runtime()
        .mark_restart_required();
    assert_eq!(
        restart_state
            .provider_balance()
            .query_all(&restart_state)
            .await
            .unwrap_err(),
        ProviderBalanceServiceError::RestartRequired
    );

    let shutdown_database =
        TestDatabase::new_sqlite_default("provider-balance-pre-shutdown.sqlite").await;
    let shutdown_state = create_test_app_state(shutdown_database).await;
    shutdown_state
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    assert_eq!(
        shutdown_state
            .provider_balance()
            .query_all(&shutdown_state)
            .await
            .unwrap_err(),
        ProviderBalanceServiceError::ShuttingDown
    );
}

#[tokio::test]
async fn two_app_states_round_trip_account_balances_without_financial_side_effects() {
    let downstream_database =
        TestDatabase::new_sqlite_default("provider-balance-closed-loop-downstream.sqlite").await;
    let positive = create_account_key(&downstream_database, "closed-loop-positive").await;
    let zero = create_account_key(&downstream_database, "closed-loop-zero").await;
    let negative = create_account_key(&downstream_database, "closed-loop-negative").await;
    downstream_database
        .execute_unbounded_fixture_batch(format!(
            "UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = 1234567890123,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {};
             UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = 0,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {};
             UPDATE credit_balance_projection
                SET revision = revision + 1,
                    available_amount_picos = -9876543210987,
                    updated_at = updated_at + 1
              WHERE credit_account_id = {};",
            positive.detail.credit_account.id,
            zero.detail.credit_account.id,
            negative.detail.credit_account.id,
        ))
        .await;

    let account_ids = [
        positive.detail.credit_account.id,
        zero.detail.credit_account.id,
        negative.detail.credit_account.id,
    ];
    let mut account_snapshots_before = Vec::new();
    let mut ledgers_before = Vec::new();
    for account_id in account_ids {
        account_snapshots_before.push(
            CreditAccountRepository::load(downstream_database.runtime().as_ref(), account_id)
                .await
                .unwrap()
                .unwrap(),
        );
        ledgers_before.push(
            CreditAccountRepository::list_transactions(
                downstream_database.runtime().as_ref(),
                account_id,
                None,
                200,
            )
            .await
            .unwrap()
            .items,
        );
    }
    let observation_time = Utc::now().timestamp_millis();
    let quota_before = ApiKeyQuotaRollupRepository::list_current_rows(
        downstream_database.runtime().as_ref(),
        observation_time,
    )
    .await
    .unwrap();
    let evidence_before = RequestRecordRepository::list(
        downstream_database.runtime().as_ref(),
        RequestRecordListQuery::default(),
    )
    .await
    .unwrap();
    assert!(evidence_before.items.is_empty());
    assert!(evidence_before.usage_facts.is_empty());
    assert!(evidence_before.cost_summaries.is_empty());

    let downstream_state = create_test_app_state(downstream_database.clone()).await;
    let default_server = TestApplicationServer::start(Arc::clone(&downstream_state), "/ai").await;
    let custom_server =
        TestApplicationServer::start(Arc::clone(&downstream_state), "/gateway").await;
    let downstream_query_counter = downstream_database.query_counter().await;
    let covered_connections = downstream_query_counter.covered_connections();
    assert!(covered_connections > 0);
    let downstream_queries_before = downstream_query_counter.queries();

    let gateway_database =
        TestDatabase::new_sqlite_default("provider-balance-closed-loop-gateway.sqlite").await;
    let gateway_state = create_test_app_state(gateway_database.clone()).await;
    let duplicate_provider_id = seed_provider(
        &gateway_state,
        90,
        format!("{}/ai/account/balance", default_server.base_url),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        &[
            positive.reveal.api_key.clone(),
            positive.reveal.api_key.clone(),
            "cyder-invalid-closed-loop".to_string(),
            positive.reveal.api_key.clone(),
        ],
    )
    .await;
    let duplicate_credentials = gateway_state
        .admin()
        .provider
        .list_provider_credentials(duplicate_provider_id)
        .await
        .unwrap();
    let disabled_credential = duplicate_credentials
        .iter()
        .find(|credential| credential.description.as_deref() == Some("credential 03"))
        .unwrap();
    gateway_state
        .admin()
        .provider
        .update_provider_credential(
            duplicate_provider_id,
            disabled_credential.id,
            crate::service::admin::provider::UpdateProviderCredentialInput {
                description: disabled_credential.description.clone(),
                is_enabled: false,
            },
        )
        .await
        .unwrap();

    let zero_provider_id = seed_provider(
        &gateway_state,
        91,
        format!("{}/gateway/account/balance", custom_server.base_url),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        std::slice::from_ref(&zero.reveal.api_key),
    )
    .await;
    let negative_provider_id = seed_provider(
        &gateway_state,
        92,
        format!("{}/gateway/account/balance", custom_server.base_url),
        "num(\"/balance\")",
        ProviderBalanceAuthType::BearerApiKey,
        false,
        std::slice::from_ref(&negative.reveal.api_key),
    )
    .await;

    for provider_id in [
        duplicate_provider_id,
        zero_provider_id,
        negative_provider_id,
    ] {
        let provider = gateway_state
            .admin()
            .provider
            .get_provider(provider_id)
            .await
            .unwrap();
        assert!(
            provider.upstream_sources.is_empty(),
            "balance URL/auth/proxy must not depend on a Source"
        );
    }

    let batch = gateway_state
        .provider_balance()
        .query_all(&gateway_state)
        .await
        .unwrap();
    assert_eq!(batch.items.len(), 3);

    let duplicate = item_by_provider(&batch, duplicate_provider_id);
    assert_eq!(duplicate.status, ProviderBalanceQueryStatus::Partial);
    assert_eq!(duplicate.balance.as_deref(), Some("2.469135780246"));
    assert_eq!((duplicate.success_count, duplicate.failure_count), (2, 1));
    assert_eq!(duplicate.keys.len(), 3, "disabled Provider Key is excluded");
    assert_eq!(
        duplicate.keys[2].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::UpstreamHttpError
    );
    assert_eq!(
        duplicate.keys[2].error.as_ref().unwrap().http_status,
        Some(401)
    );

    let zero_item = item_by_provider(&batch, zero_provider_id);
    assert_eq!(zero_item.status, ProviderBalanceQueryStatus::Success);
    assert_eq!(zero_item.balance.as_deref(), Some("0"));
    let negative_item = item_by_provider(&batch, negative_provider_id);
    assert_eq!(negative_item.status, ProviderBalanceQueryStatus::Success);
    assert_eq!(negative_item.balance.as_deref(), Some("-9.876543210987"));
    assert!(
        batch
            .items
            .iter()
            .all(|item| item.currency.as_str() == "USD")
    );

    assert_eq!(
        downstream_query_counter.queries() - downstream_queries_before,
        5 * (ACCOUNT_BALANCE_SNAPSHOT_QUERY_COUNT as u64 + 1),
        "every real /account/balance request must use one balance SQL statement plus the expected SQLite bb8 checkout validation"
    );
    assert_eq!(
        downstream_query_counter.covered_connections(),
        covered_connections,
        "the instrumented database pool must not be replaced during the measurement"
    );

    for (index, account_id) in account_ids.into_iter().enumerate() {
        let account_after =
            CreditAccountRepository::load(downstream_database.runtime().as_ref(), account_id)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(account_after, account_snapshots_before[index]);
        let ledger_after = CreditAccountRepository::list_transactions(
            downstream_database.runtime().as_ref(),
            account_id,
            None,
            200,
        )
        .await
        .unwrap()
        .items;
        assert_eq!(ledger_after, ledgers_before[index]);
    }
    assert_eq!(
        ApiKeyQuotaRollupRepository::list_current_rows(
            downstream_database.runtime().as_ref(),
            observation_time,
        )
        .await
        .unwrap(),
        quota_before
    );
    let evidence_after = RequestRecordRepository::list(
        downstream_database.runtime().as_ref(),
        RequestRecordListQuery::default(),
    )
    .await
    .unwrap();
    assert!(evidence_after.items.is_empty());
    assert!(evidence_after.usage_facts.is_empty());
    assert!(evidence_after.cost_summaries.is_empty());
    let gateway_evidence = RequestRecordRepository::list(
        gateway_database.runtime().as_ref(),
        RequestRecordListQuery::default(),
    )
    .await
    .unwrap();
    assert!(gateway_evidence.items.is_empty());
    assert!(gateway_evidence.usage_facts.is_empty());
    assert!(gateway_evidence.cost_summaries.is_empty());

    let serialized = serde_json::to_string(&batch).unwrap();
    for forbidden in [
        positive.reveal.api_key.as_str(),
        zero.reveal.api_key.as_str(),
        negative.reveal.api_key.as_str(),
        "cyder-invalid-closed-loop",
        "INVALID_API_KEY",
        "API key is invalid",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "response must not contain secrets or raw downstream bodies"
        );
    }

    default_server.stop().await;
    custom_server.stop().await;
}
