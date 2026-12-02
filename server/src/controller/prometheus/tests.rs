use std::{
    fmt,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderValue, Request, StatusCode, header},
};
use tokio::sync::oneshot;
use tower::ServiceExt;

use super::*;
use crate::{
    config::{ClientIdentityConfig, PrometheusConfig},
    controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver,
    logging::RequestCompletionFacts,
    service::{
        bootstrap::TestAppStateBuilder,
        metrics::process::{ProcessMetrics, PrometheusEncoder, PrometheusExporter},
    },
};
use cyder_database::TestDatabase;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use cyder_domain::enums::{
    DownstreamProtocol, ExecutionStage, RequestOperation, RequestRecordStatus, UpstreamProtocol,
};

const SECRET: &str = "prometheus-secret-marker-1234567890";

const fn openai_chat_api() -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    }
}

#[derive(Clone, Copy, Debug)]
enum StaticOutcome {
    Success,
    Error,
    Panic,
}

#[derive(Debug)]
struct StaticEncoder {
    outcome: StaticOutcome,
}

impl PrometheusEncoder for StaticEncoder {
    fn encode(&self) -> Result<String, fmt::Error> {
        match self.outcome {
            StaticOutcome::Success => Ok("test_metric 1\n# EOF\n".to_string()),
            StaticOutcome::Error => Err(fmt::Error),
            StaticOutcome::Panic => panic!("test-only Prometheus encoder panic"),
        }
    }
}

#[derive(Debug, Default)]
struct BlockControl {
    released: Mutex<bool>,
    release: Condvar,
}

impl BlockControl {
    fn release(&self) {
        *self
            .released
            .lock()
            .expect("release lock should be healthy") = true;
        self.release.notify_all();
    }
}

struct BlockingEncoder {
    calls: AtomicUsize,
    control: Arc<BlockControl>,
    started: Mutex<Option<oneshot::Sender<()>>>,
    finished: Mutex<Option<oneshot::Sender<()>>>,
}

impl fmt::Debug for BlockingEncoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BlockingEncoder")
            .field("calls", &self.calls.load(Ordering::Relaxed))
            .finish()
    }
}

impl PrometheusEncoder for BlockingEncoder {
    fn encode(&self) -> Result<String, fmt::Error> {
        if self.calls.fetch_add(1, Ordering::AcqRel) == 0 {
            if let Some(started) = self
                .started
                .lock()
                .expect("started lock should be healthy")
                .take()
            {
                let _ = started.send(());
            }
            let mut released = self
                .control
                .released
                .lock()
                .expect("release lock should be healthy");
            while !*released {
                released = self
                    .control
                    .release
                    .wait(released)
                    .expect("release lock should remain healthy");
            }
            if let Some(finished) = self
                .finished
                .lock()
                .expect("finished lock should be healthy")
                .take()
            {
                let _ = finished.send(());
            }
        }
        Ok("blocked_metric 1\n# EOF\n".to_string())
    }
}

fn static_exporter(
    metrics: &ProcessMetrics,
    secret: Option<&str>,
    outcome: StaticOutcome,
) -> Arc<PrometheusExporter> {
    Arc::new(PrometheusExporter::from_test_encoder(
        metrics,
        secret,
        Arc::new(StaticEncoder { outcome }),
        Duration::from_secs(2),
    ))
}

fn router(exporter: Arc<PrometheusExporter>) -> Router {
    create_prometheus_router::<()>(exporter)
}

fn request(uri: &str) -> Request<Body> {
    let mut request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request fixture should build");
    // The owned HTTP accept loop supplies the peer address before Router entry.
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<std::net::SocketAddr>().unwrap(),
    ));
    request
}

async fn body(response: Response<Body>) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 1_048_576)
            .await
            .expect("response body should read")
            .to_vec(),
    )
    .expect("response body should be UTF-8")
}

fn assert_common_headers(response: &Response<Body>) {
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL),
        Some(&HeaderValue::from_static("no-store"))
    );
    assert_eq!(
        response.headers().get(header::X_CONTENT_TYPE_OPTIONS),
        Some(&HeaderValue::from_static("nosniff"))
    );
}

fn sample_count(body: &str, metric_name: &str) -> usize {
    body.lines()
        .filter(|line| {
            !line.starts_with('#')
                && line.starts_with(metric_name)
                && line
                    .as_bytes()
                    .get(metric_name.len())
                    .is_some_and(|byte| matches!(byte, b'{' | b' '))
        })
        .count()
}

#[tokio::test]
async fn bearer_parser_is_strict_constant_digest_auth_is_safe_and_success_contract_is_exact() {
    let metrics = ProcessMetrics::new(true);
    let exporter = static_exporter(&metrics, Some(SECRET), StaticOutcome::Success);
    assert!(!exporter.log_anonymous_access_warning("127.0.0.1:8000"));
    let app = router(Arc::clone(&exporter));
    let mut unauthorized = Vec::new();
    unauthorized.push(request("/metrics"));
    for value in [
        format!("Bearer {SECRET}wrong"),
        format!("Basic {SECRET}"),
        format!("Bearer {SECRET} extra"),
        "Bearer".to_string(),
    ] {
        let mut candidate = request("/metrics");
        candidate.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&value).expect("ASCII auth fixture should parse"),
        );
        unauthorized.push(candidate);
    }
    unauthorized.push(request(&format!("/metrics?token={SECRET}")));
    let mut cookie = request("/metrics");
    cookie.headers_mut().insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("token={SECRET}")).expect("cookie fixture should parse"),
    );
    unauthorized.push(cookie);
    let mut duplicate = request("/metrics");
    duplicate.headers_mut().append(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {SECRET}")).expect("auth fixture should parse"),
    );
    duplicate.headers_mut().append(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {SECRET}")).expect("auth fixture should parse"),
    );
    unauthorized.push(duplicate);
    let mut non_utf8 = request("/metrics");
    non_utf8.headers_mut().insert(
        header::AUTHORIZATION,
        HeaderValue::from_bytes(b"Bearer \xff\xfe").expect("opaque header bytes should parse"),
    );
    unauthorized.push(non_utf8);

    let unauthorized_count = unauthorized.len();
    for request in unauthorized {
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("metrics router should respond");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_common_headers(&response);
        assert_eq!(
            response.headers().get(header::WWW_AUTHENTICATE),
            Some(&HeaderValue::from_static("Bearer"))
        );
        assert!(!body(response).await.contains(SECRET));
    }

    let mut valid = request("/metrics");
    valid.headers_mut().insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("bEaReR {SECRET}")).expect("auth fixture should parse"),
    );
    let response = app
        .oneshot(valid)
        .await
        .expect("metrics router should respond");
    assert_eq!(response.status(), StatusCode::OK);
    assert_common_headers(&response);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE),
        Some(&HeaderValue::from_static(OPENMETRICS_CONTENT_TYPE))
    );
    assert_eq!(body(response).await, "test_metric 1\n# EOF\n");

    let self_metrics = PrometheusExporter::from_process_metrics(&metrics)
        .expect("enabled metrics should expose self counters")
        .encode()
        .expect("self metrics should encode");
    assert!(self_metrics.contains(&format!(
        "cyder_api_prometheus_scrapes_total{{result=\"unauthorized\"}} {unauthorized_count}"
    )));
    assert!(self_metrics.contains("cyder_api_prometheus_scrapes_total{result=\"success\"} 1"));
    assert!(!format!("{exporter:?}{self_metrics}").contains(SECRET));
}

#[tokio::test]
async fn scrape_result_is_first_visible_on_the_following_successful_scrape() {
    let metrics = ProcessMetrics::new(true);
    let exporter = Arc::new(
        PrometheusExporter::from_process_metrics(&metrics)
            .expect("enabled process metrics should create exporter"),
    );
    let app = router(exporter);

    let first = app
        .clone()
        .oneshot(request("/metrics"))
        .await
        .expect("first scrape should respond");
    let first = body(first).await;
    assert!(!first.contains("cyder_api_prometheus_scrapes_total{result=\"success\"}"));

    let second = app
        .oneshot(request("/metrics"))
        .await
        .expect("second scrape should respond");
    let second = body(second).await;
    assert!(second.contains("cyder_api_prometheus_scrapes_total{result=\"success\"} 1"));
}

#[tokio::test]
async fn http_exposition_honors_4096_entity_budget_and_sticky_family_disable() {
    let metrics = ProcessMetrics::new(true);
    let facts = RequestCompletionFacts {
        request_status: RequestRecordStatus::Success,
        stage: ExecutionStage::DownstreamSend,
        duration_ms: 1,
        downstream_protocol: DownstreamProtocol::Openai,
        operation: Some(RequestOperation::Conversation),
        requested_response_mode: None,
        actual_response_mode: None,
        downstream_http_status: Some(200),
        response_visibility: None,
        upstream_protocol: Some(UpstreamProtocol::Openai),
        error_code: None,
    };
    for id in 1..=4_096 {
        metrics.record_proxy_completion(&facts, Some((id, openai_chat_api())));
    }
    let exporter = Arc::new(
        PrometheusExporter::from_process_metrics(&metrics)
            .expect("enabled process metrics should create exporter"),
    );
    let app = router(exporter);

    let at_limit = app
        .clone()
        .oneshot(request("/metrics"))
        .await
        .expect("at-limit scrape should respond");
    assert_eq!(at_limit.status(), StatusCode::OK);
    let at_limit = body(at_limit).await;
    assert_eq!(
        sample_count(&at_limit, "cyder_api_provider_channel_api_requests_total"),
        4_096
    );
    assert!(
        at_limit.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"requests\"} 0")
    );
    assert!(
        at_limit.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"duration\"} 1")
    );
    assert!(!at_limit.contains("cyder_api_provider_channel_api_request_duration_seconds"));

    metrics.record_proxy_completion(&facts, Some((4_097, openai_chat_api())));
    let overflowed = app
        .oneshot(request("/metrics"))
        .await
        .expect("overflow scrape should respond");
    assert_eq!(overflowed.status(), StatusCode::OK);
    let overflowed = body(overflowed).await;
    assert!(!overflowed.contains("cyder_api_provider_channel_api_requests_total{"));
    assert!(
        overflowed.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"requests\"} 1")
    );
    assert!(
        overflowed
            .contains("cyder_api_prometheus_entity_budget_overflows_total{family=\"requests\"} 1")
    );
    assert!(overflowed.contains(
        "cyder_api_proxy_requests_completed_total{downstream_protocol=\"openai\",operation=\"conversation\",status=\"success\",stage=\"downstream_send\"} 4097"
    ));
}

#[tokio::test]
async fn anonymous_mode_accepts_requests_and_warns_exactly_once_per_exporter() {
    let metrics = ProcessMetrics::new(true);
    let exporter = static_exporter(&metrics, None, StaticOutcome::Success);
    assert!(exporter.log_anonymous_access_warning("127.0.0.1:8000"));
    assert!(!exporter.log_anonymous_access_warning("127.0.0.1:8000"));

    let mut invalid_header = request("/metrics");
    invalid_header.headers_mut().insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Basic ignored-in-anonymous-mode"),
    );
    let response = router(exporter)
        .oneshot(invalid_header)
        .await
        .expect("anonymous metrics router should respond");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn encoder_error_and_panic_return_bounded_500_without_partial_exposition() {
    let metrics = ProcessMetrics::new(true);
    for outcome in [StaticOutcome::Error, StaticOutcome::Panic] {
        let response = router(static_exporter(&metrics, None, outcome))
            .oneshot(request("/metrics"))
            .await
            .expect("metrics router should isolate encoder failure");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_common_headers(&response);
        let body = body(response).await;
        assert_eq!(body, "internal error");
        assert!(!body.contains("# EOF"));
    }
    let self_metrics = PrometheusExporter::from_process_metrics(&metrics)
        .expect("enabled metrics should expose self counters")
        .encode()
        .expect("self metrics should encode");
    assert!(self_metrics.contains("cyder_api_prometheus_scrapes_total{result=\"encode_error\"} 2"));
}

#[tokio::test]
async fn concurrent_scrape_is_immediately_overloaded_until_blocking_job_releases_permit() {
    let metrics = ProcessMetrics::new(true);
    let control = Arc::new(BlockControl::default());
    let (started_tx, started_rx) = oneshot::channel();
    let (finished_tx, _finished_rx) = oneshot::channel();
    let exporter = Arc::new(PrometheusExporter::from_test_encoder(
        &metrics,
        None,
        Arc::new(BlockingEncoder {
            calls: AtomicUsize::new(0),
            control: Arc::clone(&control),
            started: Mutex::new(Some(started_tx)),
            finished: Mutex::new(Some(finished_tx)),
        }),
        Duration::from_secs(2),
    ));
    let app = router(Arc::clone(&exporter));
    let first = tokio::spawn(app.clone().oneshot(request("/metrics")));
    started_rx.await.expect("first encoder should start");

    let overloaded = app
        .clone()
        .oneshot(request("/metrics"))
        .await
        .expect("second scrape should respond");
    assert_eq!(overloaded.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body(overloaded).await, "unavailable");

    control.release();
    let first = first
        .await
        .expect("first scrape task should join")
        .expect("first scrape should respond");
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(exporter.available_encode_permits(), 1);
    let recovered = app
        .oneshot(request("/metrics"))
        .await
        .expect("released exporter should respond");
    assert_eq!(recovered.status(), StatusCode::OK);
}

#[tokio::test(start_paused = true)]
async fn timeout_keeps_permit_in_blocking_job_until_actual_completion_then_recovers() {
    let metrics = ProcessMetrics::new(true);
    let control = Arc::new(BlockControl::default());
    let (started_tx, started_rx) = oneshot::channel();
    let (finished_tx, finished_rx) = oneshot::channel();
    let exporter = Arc::new(PrometheusExporter::from_test_encoder(
        &metrics,
        None,
        Arc::new(BlockingEncoder {
            calls: AtomicUsize::new(0),
            control: Arc::clone(&control),
            started: Mutex::new(Some(started_tx)),
            finished: Mutex::new(Some(finished_tx)),
        }),
        Duration::from_millis(25),
    ));
    let app = router(Arc::clone(&exporter));
    let first = tokio::spawn(app.clone().oneshot(request("/metrics")));
    started_rx.await.expect("first encoder should start");
    tokio::time::advance(Duration::from_millis(26)).await;
    let timed_out = first
        .await
        .expect("timed-out scrape task should join")
        .expect("timed-out scrape should respond");
    assert_eq!(timed_out.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(exporter.available_encode_permits(), 0);

    let overloaded = app
        .clone()
        .oneshot(request("/metrics"))
        .await
        .expect("scrape during detached blocking encode should respond");
    assert_eq!(overloaded.status(), StatusCode::SERVICE_UNAVAILABLE);
    control.release();
    finished_rx.await.expect("blocking encoder should finish");
    // The encoder sends finished before its caller drops the owned permit.
    // Yield counts do not synchronize with that separate OS thread under load.
    tokio::time::resume();
    tokio::time::timeout(Duration::from_secs(5), async {
        while exporter.available_encode_permits() == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("completed blocking job should release its permit");
    assert_eq!(exporter.available_encode_permits(), 1);
    let recovered = app
        .oneshot(request("/metrics"))
        .await
        .expect("exporter should recover after blocking completion");
    assert_eq!(recovered.status(), StatusCode::OK);

    let self_metrics = PrometheusExporter::from_process_metrics(&metrics)
        .expect("enabled metrics should expose self counters")
        .encode()
        .expect("self metrics should encode");
    for expected in [
        "cyder_api_prometheus_scrapes_total{result=\"timeout\"} 1",
        "cyder_api_prometheus_scrapes_total{result=\"overloaded\"} 1",
        "cyder_api_prometheus_scrapes_total{result=\"success\"} 1",
    ] {
        assert!(self_metrics.contains(expected), "missing {expected}");
    }
}

#[tokio::test]
async fn root_metrics_is_independent_of_fixed_api_roots_and_disabled_mode_is_404() {
    let enabled = Arc::new(
        TestAppStateBuilder::new(
            TestDatabase::new_sqlite_default("prometheus-root-enabled.sqlite").await,
        )
        .prometheus_config(PrometheusConfig {
            enabled: true,
            secret: None,
        })
        .build()
        .await,
    );
    enabled
        .start_background_workers()
        .await
        .expect("enabled metrics fixture should satisfy the startup barrier");
    let resolver = Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default()));

    {
        let app = create_application_router(Arc::clone(&enabled), Arc::clone(&resolver))
            .with_state(Arc::clone(&enabled));
        let metrics = app
            .clone()
            .oneshot(request("/metrics"))
            .await
            .expect("root metrics route should respond");
        assert_eq!(metrics.status(), StatusCode::OK);
        let metrics = body(metrics).await;
        assert!(metrics.ends_with("# EOF\n"));
        assert_eq!(
            sample_count(&metrics, "cyder_api_supervised_task_state"),
            crate::service::lifecycle::TASK_COUNT
        );
        assert!(!metrics.contains("state=\"STARTING\""));

        let health = app
            .clone()
            .oneshot(request("/api/health"))
            .await
            .expect("system route should remain available");
        assert_eq!(health.status(), StatusCode::OK);

        for path in ["/api/metrics", "/ai/metrics", "/ai/health"] {
            let nested_metrics = app
                .clone()
                .oneshot(request(path))
                .await
                .expect("fixed-route fallback should respond");
            assert_eq!(nested_metrics.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }

    let disabled = Arc::new(
        TestAppStateBuilder::new(
            TestDatabase::new_sqlite_default("prometheus-root-disabled.sqlite").await,
        )
        .build()
        .await,
    );
    let disabled_app = create_application_router(Arc::clone(&disabled), Arc::clone(&resolver))
        .with_state(Arc::clone(&disabled));
    assert_eq!(
        disabled_app
            .clone()
            .oneshot(request("/metrics"))
            .await
            .expect("disabled root should respond")
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        disabled_app
            .oneshot(request("/api/health"))
            .await
            .expect("disabled root should preserve system routes")
            .status(),
        StatusCode::OK
    );

    enabled.shutdown_persistence().await;
    disabled.shutdown_persistence().await;
}
