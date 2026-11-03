use super::*;
use crate::service::{
    app_state::AppState,
    bootstrap::TestAppStateBuilder,
    secret_encryption::{SecretDomain, SensitiveSecret},
};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Response, StatusCode},
    routing::get,
};
use cyder_database::{
    TestDatabase,
    provider::{
        NewProvider, NewProviderCredential, ProviderBalanceQueryRepository,
        ProviderCredentialRepository, ProviderRepository,
    },
};
use cyder_domain::{
    channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
        KnownApiRootConfig, OpenrouterChannelConfig,
    },
    enums::ProviderApiKeyMode,
    provider::balance::AllowanceData,
};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::Notify;
const NOW: i64 = 1_700_000_000_000;

#[derive(Clone)]
pub(crate) struct Reply {
    status: StatusCode,
    body: Vec<u8>,
    encoding: Option<&'static str>,
}
impl Reply {
    pub(crate) fn json(body: &str) -> Self {
        Self {
            status: StatusCode::OK,
            body: body.as_bytes().to_vec(),
            encoding: None,
        }
    }
}
async fn upstream(
    State(replies): State<Arc<HashMap<String, Reply>>>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response<Body> {
    let auth = headers.get("authorization").unwrap().to_str().unwrap();
    let secret = auth.strip_prefix("Bearer ").unwrap();
    let reply = replies
        .get(&format!("{secret}|{}", uri.path()))
        .or_else(|| replies.get(secret))
        .expect("synthetic reply for exact captured request");
    let mut response = Response::builder().status(reply.status);
    if let Some(encoding) = reply.encoding {
        response = response.header("content-encoding", encoding);
    }
    if reply.status.is_redirection() {
        response = response.header("location", "/must-not-follow");
    }
    response.body(Body::from(reply.body.clone())).unwrap()
}
struct MockTransport {
    local_url: String,
    calls: Mutex<Vec<reqwest::Url>>,
    active: AtomicUsize,
    peak: AtomicUsize,
    entered: Notify,
    gate: Option<Arc<Notify>>,
}
struct Active<'a>(&'a AtomicUsize);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
#[async_trait::async_trait]
impl BalanceHttpTransport for MockTransport {
    async fn send(
        &self,
        client: &reqwest::Client,
        url: reqwest::Url,
        headers: HeaderMap,
    ) -> Result<reqwest::Response, reqwest::Error> {
        assert_eq!(headers.get("accept").unwrap(), "application/json");
        assert!(headers.contains_key("authorization"));
        assert!(!headers.contains_key("x-api-key"));
        assert!(!headers.contains_key("x-goog-api-key"));
        assert!(!headers.contains_key("x-opencode-session"));
        assert!(!headers.contains_key("cookie"));
        assert!(!headers.contains_key("x-opencode-org-id"));
        self.calls.lock().unwrap().push(url.clone());
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        let _active = Active(&self.active);
        self.peak.fetch_max(active, Ordering::SeqCst);
        self.entered.notify_one();
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        client
            .get(format!(
                "{}{}",
                self.local_url.trim_end_matches('/'),
                url.path()
            ))
            .headers(headers)
            .send()
            .await
    }
}
pub(crate) struct Fixture {
    pub(crate) db: TestDatabase,
    pub(crate) state: Arc<AppState>,
    service: Arc<ProviderBalanceService>,
    transport: Arc<MockTransport>,
    server: tokio::task::JoinHandle<()>,
}
impl Fixture {
    pub(crate) async fn new(
        replies: HashMap<String, Reply>,
        gate: Option<Arc<Notify>>,
        concurrency: usize,
        timeout: Duration,
    ) -> Self {
        let db = TestDatabase::new_sqlite_default("current32-balance-service.sqlite").await;
        let config = serde_yaml::from_str(
            "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
        )
        .unwrap();
        let mut state = TestAppStateBuilder::new(db.clone())
            .secret_encryption_config(config)
            .build()
            .await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local_url = format!("http://{}/", listener.local_addr().unwrap());
        let router = Router::new()
            .fallback(get(upstream))
            .with_state(Arc::new(replies));
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let transport = Arc::new(MockTransport {
            local_url,
            calls: Mutex::new(vec![]),
            active: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            entered: Notify::new(),
            gate,
        });
        let mut service = ProviderBalanceService::with_limits(concurrency, timeout);
        service.transport = transport.clone();
        let service = Arc::new(service);
        state.set_provider_balance_for_test(service.clone());
        Self {
            db,
            state: Arc::new(state),
            service,
            transport,
            server,
        }
    }
    pub(crate) async fn seed(
        &self,
        channel: ChannelType,
        secrets: &[&str],
        proxy: bool,
    ) -> (i64, Vec<i64>) {
        let runtime = self.state.database();
        let id = runtime.id_generator().generate_id();
        let mut config = KnownApiRootConfig::for_channel(channel);
        config.base_url_override = Some("https://untrusted-override.invalid/v1".into());
        config.use_proxy = proxy;
        let channel_config = match channel {
            ChannelType::Deepseek => ChannelConfig::Deepseek(config),
            ChannelType::Siliconflow => ChannelConfig::Siliconflow(config),
            ChannelType::Clinepass => ChannelConfig::Clinepass(config),
            ChannelType::CommandCode => ChannelConfig::CommandCode(config),
            ChannelType::OpencodeGo => ChannelConfig::OpencodeGo(cyder_domain::channel::OpencodeGoChannelConfig {
                base_url_override:config.base_url_override,use_proxy:proxy,
                options:cyder_domain::channel::OpencodeGoOptions { fixed_session_id:Some("generation-only-fixed-session".into()) },
                ..cyder_domain::channel::OpencodeGoChannelConfig::for_channel()
            }),
            ChannelType::NewApi => ChannelConfig::from_json(channel, CHANNEL_CONFIG_STRUCTURE_VERSION, &serde_json::json!({"base_url":"https://deployment.invalid/prefix/","use_proxy":proxy,"generation_api_policy":config.generation_api_policy}).to_string()).unwrap(),
            ChannelType::Openrouter => ChannelConfig::Openrouter(OpenrouterChannelConfig {
                base_url_override: config.base_url_override,
                use_proxy: proxy,
                ..OpenrouterChannelConfig::for_channel()
            }),
            ChannelType::OpenaiCompatible | ChannelType::ResponsesCompatible | ChannelType::AnthropicCompatible | ChannelType::GeminiCompatible => ChannelConfig::from_json(channel, CHANNEL_CONFIG_STRUCTURE_VERSION, &serde_json::json!({"base_url":"https://unsupported.invalid/v1","use_proxy":false,"generation_api_policy":config.generation_api_policy}).to_string()).unwrap(),
            _ => panic!("fixed test strategy"),
        };
        ProviderRepository::create(
            runtime,
            &NewProvider {
                id,
                provider_key: format!("synthetic-{id}"),
                name: format!("Synthetic {id}"),
                is_enabled: true,
                created_at: NOW,
                updated_at: NOW,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: channel,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config,
            },
        )
        .await
        .unwrap();
        let mut ids = vec![];
        for (ordinal, value) in secrets.iter().enumerate() {
            let key = runtime.id_generator().generate_id();
            let secret = SensitiveSecret::new((*value).into());
            ProviderCredentialRepository::create(
                runtime,
                &NewProviderCredential {
                    id: key,
                    provider_id: id,
                    credential_form: ChannelCredentialForm::ApiKey,
                    description: Some(format!("Key {ordinal}")),
                    key_mask: "safe****mask".into(),
                    encrypted_secret: self
                        .state
                        .secret_encryption()
                        .encrypt_current(SecretDomain::ProviderApiKey(key), &secret)
                        .unwrap()
                        .to_stored_envelope(),
                    secret_hmac: self
                        .state
                        .secret_encryption()
                        .provider_secret_fingerprint(id, &secret)
                        .unwrap()
                        .as_str()
                        .into(),
                    is_enabled: true,
                    created_at: NOW + ordinal as i64,
                    updated_at: NOW + ordinal as i64,
                },
            )
            .await
            .unwrap();
            ids.push(key);
        }
        (id, ids)
    }
    pub(crate) fn call_count(&self) -> usize {
        self.transport.calls.lock().unwrap().len()
    }
    async fn wait_calls(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let notified = self.transport.entered.notified();
                if self.transport.calls.lock().unwrap().len() >= count {
                    break;
                }
                notified.await;
            }
        })
        .await
        .unwrap();
    }
    pub(crate) async fn close(self) {
        self.server.abort();
        self.state.shutdown_persistence().await;
    }
}
fn deepseek(value: &str) -> Reply {
    Reply::json(&format!(
        r#"{{"is_available":true,"balance_infos":[{{"currency":"USD","total_balance":"99"}},{{"currency":"CNY","total_balance":"{value}"}}]}}"#
    ))
}
fn replies(values: &[(&str, Reply)]) -> HashMap<String, Reply> {
    values
        .iter()
        .map(|(key, value)| ((*key).into(), value.clone()))
        .collect()
}

#[test]
fn provider_balance_limits_are_bounded() {
    let service = ProviderBalanceService::new();
    assert_eq!(service.available_permits(), 16);
    assert_eq!(service.key_timeout, Duration::from_secs(5));
    assert_eq!(PROVIDER_BALANCE_BODY_LIMIT_BYTES, 64 * 1024);
}

#[tokio::test]
async fn phase1_balance_strategy_partial_fixed_endpoints_and_safe_http_failures() {
    let fixture = Fixture::new(
        replies(&[
            ("good", deepseek("1.234567890123456789")),
            (
                "forbidden",
                Reply {
                    status: StatusCode::FORBIDDEN,
                    body: b"private raw provider error".to_vec(),
                    encoding: None,
                },
            ),
            (
                "business",
                Reply::json(r#"{"error":{"code":403,"message":"private raw business error"}}"#),
            ),
            (
                "router|/api/v1/key",
                Reply::json(
                    r#"{"data":{"limit":9007199254740993,"limit_remaining":9007199254740991}}"#,
                ),
            ),
            (
                "router|/api/v1/credits",
                Reply {
                    status: StatusCode::FORBIDDEN,
                    body: b"private credit permission error".to_vec(),
                    encoding: None,
                },
            ),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    fixture
        .seed(ChannelType::Deepseek, &["good", "forbidden"], false)
        .await;
    fixture
        .seed(ChannelType::Openrouter, &["business"], false)
        .await;
    fixture
        .seed(ChannelType::Openrouter, &["router", "forbidden"], false)
        .await;
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    assert_eq!(result.items.len(), 3);
    let deep = &result.items[0];
    assert_eq!(deep.status, ProviderBalanceQueryStatus::Partial);
    assert_eq!(
        money_remaining(deep, "CNY").as_deref(),
        Some("1.234567890123456789")
    );
    assert_eq!(deep.keys[1].error.as_ref().unwrap().http_status, Some(403));
    assert_eq!(result.items[1].status, ProviderBalanceQueryStatus::Failed);
    assert_eq!(result.items[1].groups.len(), 2);
    for metric in &result.items[1].keys[0].metrics {
        assert_eq!(
            metric.state(),
            cyder_domain::provider::balance::AllowanceState::Failed
        );
        assert_eq!(
            metric.error.as_ref().unwrap().code,
            ProviderBalanceQueryErrorCode::UpstreamBusinessError
        );
    }
    assert_eq!(
        money_remaining(&result.items[2], "USD").as_deref(),
        Some("9007199254740991")
    );
    assert_eq!(result.items[2].status, ProviderBalanceQueryStatus::Partial);
    for metric in &result.items[2].keys[1].metrics {
        assert_eq!(metric.error.as_ref().unwrap().http_status, Some(403));
    }
    let json = serde_json::to_string(&result).unwrap();
    for forbidden in [
        "private raw",
        "Bearer",
        "secret_hmac",
        "secret_ciphertext",
        "untrusted-override",
    ] {
        assert!(!json.contains(forbidden));
    }
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 8);
    fixture.close().await;
}

#[tokio::test]
async fn provider_balance_siliconflow_is_unavailable_and_never_sends_http() {
    let fixture = Fixture::new(
        replies(&[
            ("deep", deepseek("0")),
            (
                "router|/api/v1/key",
                Reply::json(r#"{"data":{"limit":1,"limit_remaining":1}}"#),
            ),
            (
                "router|/api/v1/credits",
                Reply::json(r#"{"data":{"total_credits":1,"total_usage":0}}"#),
            ),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    let (siliconflow, _) = fixture
        .seed(ChannelType::Siliconflow, &["retired"], false)
        .await;
    assert!(
        fixture
            .service
            .query_allowances(
                &fixture.state,
                cyder_database::provider::AllowanceQueryScope::All
            )
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(fixture.transport.calls.lock().unwrap().is_empty());
    let summaries = ProviderRepository::list_summary(fixture.state.database())
        .await
        .unwrap();
    assert!(
        !summaries
            .iter()
            .find(|item| item.id == siliconflow)
            .unwrap()
            .balance_query_available
    );
    let detail = ProviderRepository::get_detail_by_id(fixture.state.database(), siliconflow)
        .await
        .unwrap();
    assert_eq!(detail.provider.channel_type, ChannelType::Siliconflow);
    assert_eq!(
        detail.provider.channel_config.channel_type(),
        ChannelType::Siliconflow
    );

    fixture.seed(ChannelType::Deepseek, &["deep"], false).await;
    fixture
        .seed(ChannelType::Openrouter, &["router"], false)
        .await;
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(
        result
            .items
            .iter()
            .all(|item| item.provider_id != siliconflow)
    );
    let calls = fixture.transport.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls
            .iter()
            .filter(|url| url.as_str() == "https://api.deepseek.com/user/balance")
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|url| url.as_str() == "https://openrouter.ai/api/v1/key")
            .count(),
        1
    );
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_response_limits_encoding_and_redirect_are_bounded() {
    use std::io::Write;
    let large = "x".repeat(PROVIDER_BALANCE_BODY_LIMIT_BYTES + 1);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(large.as_bytes()).unwrap();
    let compressed = encoder.finish().unwrap();
    assert!(compressed.len() < 1024);
    let fixture = Fixture::new(
        replies(&[
            ("raw", Reply::json(&large)),
            (
                "decoded",
                Reply {
                    status: StatusCode::OK,
                    body: compressed,
                    encoding: Some("gzip"),
                },
            ),
            (
                "encoding",
                Reply {
                    status: StatusCode::OK,
                    body: b"private".to_vec(),
                    encoding: Some("br"),
                },
            ),
            (
                "redirect",
                Reply {
                    status: StatusCode::TEMPORARY_REDIRECT,
                    body: b"private".to_vec(),
                    encoding: None,
                },
            ),
            ("invalid", Reply::json("private invalid JSON")),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    fixture
        .seed(
            ChannelType::Deepseek,
            &["raw", "decoded", "encoding", "redirect", "invalid"],
            false,
        )
        .await;
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    let keys = &result.items[0].keys;
    assert_eq!(
        keys[0].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::ResponseTooLarge
    );
    assert_eq!(
        keys[1].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::ResponseTooLarge
    );
    assert_eq!(
        keys[2].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::UnsupportedEncoding
    );
    assert_eq!(keys[3].error.as_ref().unwrap().http_status, Some(307));
    assert_eq!(
        keys[4].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::InvalidJson
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 5);
    assert_eq!(result.items[0].groups.len(), 0);
    assert!(!serde_json::to_string(&result).unwrap().contains("private"));
    fixture.close().await;
}

#[tokio::test]
async fn provider_balance_unknown_owners_keep_separate_exact_amounts() {
    let fixture = Fixture::new(
        replies(&[
            ("max", deepseek("79228162514264337593543950335")),
            ("one", deepseek("1")),
        ]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    fixture
        .seed(ChannelType::Deepseek, &["max", "one"], false)
        .await;
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    let item = &result.items[0];
    assert_eq!(item.success_count, 2);
    assert_eq!(item.status, ProviderBalanceQueryStatus::Success);
    assert_eq!(item.groups.len(), 4);
    assert_eq!(
        money_remaining(item, "CNY").as_deref(),
        Some("79228162514264337593543950335")
    );
    assert!(item.error.is_none());
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_deleted_queued_credential_never_reaches_transport() {
    let gate = Arc::new(Notify::new());
    let fixture = Fixture::new(
        replies(&[("first", deepseek("1")), ("deleted", deepseek("2"))]),
        Some(gate.clone()),
        1,
        Duration::from_secs(5),
    )
    .await;
    let (id, keys) = fixture
        .seed(ChannelType::Deepseek, &["first", "deleted"], false)
        .await;
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let query = tokio::spawn(async move {
        service
            .query_allowances(&state, cyder_database::provider::AllowanceQueryScope::All)
            .await
            .unwrap()
    });
    fixture.wait_calls(1).await;
    ProviderCredentialRepository::delete(fixture.state.database(), id, keys[1], 1)
        .await
        .unwrap();
    gate.notify_one();
    let result = tokio::time::timeout(Duration::from_secs(3), query)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.items[0].status, ProviderBalanceQueryStatus::Partial);
    assert_eq!(
        result.items[0].keys[1].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::CredentialUnavailable
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 1);
    assert_eq!(fixture.service.available_permits(), 1);
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_global_concurrency_and_shutdown_cancel_active_and_queued() {
    let gate = Arc::new(Notify::new());
    let fixture = Fixture::new(
        (0..24)
            .map(|index| (format!("blocked-{index}"), deepseek("1")))
            .collect(),
        Some(gate),
        16,
        Duration::from_secs(5),
    )
    .await;
    fixture
        .seed(
            ChannelType::Deepseek,
            &(0..24)
                .map(|index| format!("blocked-{index}"))
                .collect::<Vec<_>>()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            false,
        )
        .await;
    let service = fixture.service.clone();
    let state = fixture.state.clone();
    let query = tokio::spawn(async move {
        service
            .query_allowances(&state, cyder_database::provider::AllowanceQueryScope::All)
            .await
            .unwrap()
    });
    fixture.wait_calls(16).await;
    assert_eq!(fixture.transport.active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.service.available_permits(), 0);
    fixture.state.notify_external_shutdown();
    let result = tokio::time::timeout(Duration::from_secs(2), query)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.items[0].failure_count, 24);
    assert!(result.items[0].keys.iter().all(|key|key.error.as_ref().unwrap().code==ProviderBalanceQueryErrorCode::Cancelled));
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 16);
    assert_eq!(fixture.transport.peak.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.transport.active.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.service.available_permits(), 16);
    assert_eq!(
        fixture
            .service
            .query_allowances(
                &fixture.state,
                cyder_database::provider::AllowanceQueryScope::All
            )
            .await
            .unwrap_err(),
        ProviderBalanceServiceError::ShuttingDown
    );
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_deadline_starts_after_permit_and_includes_transport() {
    let fixture = Fixture::new(
        replies(&[("blocked", deepseek("1")), ("queued", deepseek("1"))]),
        Some(Arc::new(Notify::new())),
        1,
        Duration::from_millis(100),
    )
    .await;
    fixture
        .seed(ChannelType::Deepseek, &["blocked", "queued"], false)
        .await;
    let start = tokio::time::Instant::now();
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(190));
    assert!(
        result.items[0]
            .keys
            .iter()
            .all(|key| key.error.as_ref().unwrap().code == ProviderBalanceQueryErrorCode::Timeout)
    );
    assert_eq!(fixture.transport.calls.lock().unwrap().len(), 2);
    assert_eq!(fixture.service.available_permits(), 1);
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_current_network_proxy_is_required_before_http() {
    let fixture = Fixture::new(
        replies(&[("proxy", deepseek("1"))]),
        None,
        16,
        Duration::from_secs(5),
    )
    .await;
    fixture.seed(ChannelType::Deepseek, &["proxy"], true).await;
    assert_eq!(
        ProviderBalanceQueryRepository::list_targets(fixture.state.database())
            .await
            .unwrap()
            .len(),
        1
    );
    let result = fixture
        .service
        .query_allowances(
            &fixture.state,
            cyder_database::provider::AllowanceQueryScope::All,
        )
        .await
        .unwrap();
    assert_eq!(
        result.items[0].keys[0].error.as_ref().unwrap().code,
        ProviderBalanceQueryErrorCode::ProxyNotConfigured
    );
    assert!(fixture.transport.calls.lock().unwrap().is_empty());
    fixture.close().await;
}

#[tokio::test]
async fn phase1_balance_strategy_compatible_providers_never_send_http() {
    let fixture = Fixture::new(HashMap::new(), None, 16, Duration::from_secs(5)).await;
    for channel in [
        ChannelType::OpenaiCompatible,
        ChannelType::ResponsesCompatible,
        ChannelType::AnthropicCompatible,
        ChannelType::GeminiCompatible,
    ] {
        fixture
            .seed(channel, &["unsupported-synthetic"], false)
            .await;
    }
    assert!(
        ProviderBalanceQueryRepository::list_available_provider_ids(fixture.state.database())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        fixture
            .service
            .query_allowances(
                &fixture.state,
                cyder_database::provider::AllowanceQueryScope::All
            )
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert!(fixture.transport.calls.lock().unwrap().is_empty());
    fixture.close().await;
}

mod allowance;

mod go_command;

fn money_remaining(item: &ProviderBalanceItemResult, currency: &str) -> Option<String> {
    item.keys
        .iter()
        .flat_map(|key| &key.metrics)
        .find_map(|metric| match metric.data() {
            AllowanceData::Money(Some(value)) if value.currency.as_str() == currency => {
                Some(value.remaining.to_string())
            }
            _ => None,
        })
}
