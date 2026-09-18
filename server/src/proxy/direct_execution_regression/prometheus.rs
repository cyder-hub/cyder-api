use super::*;

use std::{
    fmt,
    sync::{Arc, Condvar, Mutex},
};

use axum::http::Request;
use tower::ServiceExt;

use crate::{
    controller::create_prometheus_router,
    service::metrics::process::{PrometheusEncoder, PrometheusExporter},
};

fn metric_sum(body: &str, metric_name: &str, required_labels: &[String]) -> f64 {
    body.lines()
        .filter_map(|line| {
            if line.starts_with('#') {
                return None;
            }
            let mut fields = line.split_ascii_whitespace();
            let sample = fields.next()?;
            let value = fields.next()?.parse::<f64>().ok()?;
            let sample_name = sample.split_once('{').map_or(sample, |(name, _)| name);
            (sample_name == metric_name
                && required_labels.iter().all(|label| sample.contains(label)))
            .then_some(value)
        })
        .sum()
}

async fn scrape(app_state: &Arc<AppState>) -> (StatusCode, String) {
    let exporter = Arc::clone(
        app_state
            .prometheus_exporter()
            .expect("Prometheus-enabled fixture should own an exporter"),
    );
    let response = create_prometheus_router::<()>(exporter)
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .expect("scrape request should build"),
        )
        .await
        .expect("Prometheus router should respond");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("Prometheus body should read");
    (
        status,
        String::from_utf8(body.to_vec()).expect("Prometheus body should be UTF-8"),
    )
}

fn assert_descriptor_and_label_allowlist(body: &str) {
    const ALLOWED_DESCRIPTOR_PREFIXES: &[&str] = &[
        "cyder_api_process_",
        "cyder_api_prometheus_",
        "cyder_api_proxy_",
        "cyder_api_provider_channel_api_",
        "cyder_api_usage_",
        "cyder_api_cost_",
        "cyder_api_governance_",
        "cyder_api_transform_",
        "cyder_api_evidence_writer_",
        "cyder_api_artifact_writer_",
        "cyder_api_database_runtime_",
        "cyder_api_metrics_reconciliation_",
        "cyder_api_supervised_task_",
    ];
    const ALLOWED_LABELS: &[&str] = &[
        "amount_kind",
        "api_id",
        "backend",
        "billability",
        "billing_mode",
        "class",
        "completeness",
        "component",
        "currency",
        "dimension",
        "downstream_protocol",
        "error_code",
        "failure",
        "category",
        "family",
        "finality",
        "le",
        "meter",
        "operation",
        "outcome",
        "provider_id",
        "channel_type",
        "rating_status",
        "reason",
        "result",
        "segment",
        "source",
        "stage",
        "state",
        "status",
        "policy",
        "task_id",
        "upstream_protocol",
    ];

    let mut descriptors = BTreeSet::new();
    for line in body.lines().filter(|line| line.starts_with("# HELP ")) {
        let name = line
            .split_ascii_whitespace()
            .nth(2)
            .expect("HELP descriptor should have a name");
        assert!(
            ALLOWED_DESCRIPTOR_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix)),
            "descriptor is outside the R8.2 allowlist: {name}"
        );
        assert!(
            descriptors.insert(name),
            "descriptor must appear exactly once: {name}"
        );
    }
    assert!(!descriptors.is_empty());

    for line in body
        .lines()
        .filter(|line| !line.starts_with('#') && line.contains('{'))
    {
        let labels = line
            .split_once('{')
            .and_then(|(_, rest)| rest.split_once('}'))
            .map(|(labels, _)| labels)
            .expect("labeled sample should close labels");
        for label in labels.split(',') {
            let key = label
                .split_once('=')
                .map(|(key, _)| key)
                .expect("label should contain equals");
            assert!(
                ALLOWED_LABELS.contains(&key),
                "label is outside the R8.2 allowlist: {key} in {line}"
            );
        }
    }
}

#[test]
fn r82_prometheus_four_protocol_http_exposition_matches_real_proxy_and_evidence() {
    for (protocol_name, fixture) in fixtures() {
        let case_name = format!("r82-prometheus-{protocol_name}-http-exposition");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new_with_process_metrics(
                context.clone(),
                &fixture,
                &upstream.base_url,
            )
            .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("proxy response body should read");
            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(record.request_id, request_id);
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &record.request_id,
            )
            .await
            .expect("persisted transform diagnostics should query");
            let expected_transform_segments = diagnostics.transform_segments.len() as f64;

            let (status, body) = scrape(&router.app_state).await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.ends_with("# EOF\n"));
            let protocol = crate::logging::downstream_protocol_name(fixture.protocol);
            let protocol_label = vec![format!("downstream_protocol=\"{protocol}\"")];
            for (name, expected) in [
                ("cyder_api_proxy_requests_started_total", 1.0),
                ("cyder_api_proxy_requests_completed_total", 1.0),
                ("cyder_api_proxy_request_duration_seconds_count", 1.0),
                ("cyder_api_proxy_requests_in_flight", 0.0),
            ] {
                assert_eq!(
                    metric_sum(&body, name, &protocol_label),
                    expected,
                    "{case_name}: {name}\n{body}"
                );
            }
            let selected_api = record
                .target
                .as_ref()
                .and_then(|target| target.channel_api.as_ref())
                .expect("successful proxy record should freeze one Channel API")
                .identity
                .api();
            let entity_labels = vec![
                format!("provider_id=\"{}\"", router.provider_id),
                format!("channel_type=\"{}\"", selected_api.channel_type.as_str()),
                format!("api_id=\"{}\"", selected_api.api_id.as_str()),
            ];
            assert_eq!(
                metric_sum(
                    &body,
                    "cyder_api_provider_channel_api_requests_total",
                    &entity_labels,
                ),
                1.0,
                "{case_name}: entity request"
            );
            assert_eq!(
                metric_sum(
                    &body,
                    "cyder_api_provider_channel_api_request_duration_seconds_count",
                    &entity_labels,
                ),
                1.0,
                "{case_name}: entity duration"
            );
            assert_eq!(metric_sum(&body, "cyder_api_usage_facts_total", &[]), 1.0);
            assert_eq!(metric_sum(&body, "cyder_api_cost_facts_total", &[]), 1.0);
            assert_eq!(
                metric_sum(&body, "cyder_api_transform_segment_outcomes_total", &[]),
                expected_transform_segments,
                "{case_name}: Transform samples must equal persisted segment summaries"
            );
            for runtime_sample in [
                "cyder_api_evidence_writer_queue_capacity ",
                "cyder_api_artifact_writer_queue_capacity ",
                "cyder_api_database_runtime_active{backend=\"sqlite\"}",
            ] {
                assert!(body.contains(runtime_sample), "missing {runtime_sample}");
            }
            assert_descriptor_and_label_allowlist(&body);
            let requested_model = router.requested_model();
            for forbidden in [
                router.downstream_key.as_str(),
                router.downstream_key_name.as_str(),
                PROVIDER_SECRET,
                router.provider_key.as_str(),
                router.provider_name.as_str(),
                router.model_name.as_str(),
                requested_model.as_str(),
                upstream.base_url.as_str(),
                request_id.as_str(),
                DIRECT_CLIENT_REQUEST_ID,
                "baseline ping",
                "baseline pong",
            ] {
                assert!(
                    forbidden.is_empty() || !body.contains(forbidden),
                    "{case_name}: exposition leaked forbidden marker"
                );
            }
            for forbidden_name in [
                "api_key_id",
                "model_id",
                "logical_model",
                "request_id",
                "rollup",
                "replay",
            ] {
                assert!(
                    !body.contains(forbidden_name),
                    "{case_name}: {forbidden_name}"
                );
            }

            if protocol_name == "openai" {
                let reset_state = Arc::new(
                    crate::service::bootstrap::TestAppStateBuilder::new(context)
                        .prometheus_config(PrometheusConfig {
                            enabled: true,
                            secret: None,
                        })
                        .build()
                        .await,
                );
                let (_, reset_body) = scrape(&reset_state).await;
                for absent in [
                    "cyder_api_proxy_requests_started_total{",
                    "cyder_api_proxy_requests_completed_total{",
                    "cyder_api_usage_facts_total{",
                    "cyder_api_cost_facts_total{",
                    "cyder_api_transform_segment_outcomes_total{",
                    "cyder_api_provider_channel_api_requests_total{",
                ] {
                    assert!(
                        !reset_body.contains(absent),
                        "new AppState must not replay persisted history: {absent}"
                    );
                }
                assert!(reset_body.contains("cyder_api_process_start_time_seconds "));
                assert!(reset_body.contains("cyder_api_evidence_writer_queue_depth 0"));
            }

            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[derive(Debug, Default)]
struct BlockingFailureControl {
    released: Mutex<bool>,
    release: Condvar,
}

impl BlockingFailureControl {
    fn release(&self) {
        *self
            .released
            .lock()
            .expect("release lock should be healthy") = true;
        self.release.notify_all();
    }
}

struct BlockingFailureEncoder {
    control: Arc<BlockingFailureControl>,
    started: Mutex<Option<oneshot::Sender<()>>>,
}

impl fmt::Debug for BlockingFailureEncoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BlockingFailureEncoder")
    }
}

impl PrometheusEncoder for BlockingFailureEncoder {
    fn encode(&self) -> Result<String, fmt::Error> {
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
        Err(fmt::Error)
    }
}

#[test]
fn r82_blocked_failing_scrape_is_orthogonal_to_real_proxy_and_evidence() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let mut router =
            RouterFixture::new_with_process_metrics(context, &fixture, &upstream.base_url).await;
        let control = Arc::new(BlockingFailureControl::default());
        let (started_tx, started_rx) = oneshot::channel();
        let exporter = Arc::new(PrometheusExporter::from_test_encoder(
            router.app_state.process_metrics(),
            None,
            Arc::new(BlockingFailureEncoder {
                control: Arc::clone(&control),
                started: Mutex::new(Some(started_tx)),
            }),
            Duration::from_secs(2),
        ));
        let mut app_state = (*router.app_state).clone();
        app_state.replace_prometheus_exporter_for_test(Arc::clone(&exporter));
        router.app_state = Arc::new(app_state);

        let scrape_task = tokio::spawn(
            create_prometheus_router::<()>(exporter).oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("scrape request should build"),
            ),
        );
        started_rx.await.expect("blocking scrape should start");

        let response = timeout(
            Duration::from_secs(2),
            router.send(&fixture, false, &fixture.request.downstream),
        )
        .await
        .expect("real Proxy must not wait for Prometheus encode permit");
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("proxy response should remain readable");
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(upstream.requests().await.len(), 1);

        control.release();
        let failed_scrape = scrape_task
            .await
            .expect("scrape task should join")
            .expect("scrape router should respond");
        assert_eq!(failed_scrape.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let failed_body = axum::body::to_bytes(failed_scrape.into_body(), usize::MAX)
            .await
            .expect("failed scrape body should read");
        assert_eq!(failed_body.as_ref(), b"internal error");

        let body = PrometheusExporter::from_process_metrics(router.app_state.process_metrics())
            .expect("process metrics should remain encodable")
            .encode()
            .expect("independent registry should encode");
        assert!(body.contains("cyder_api_proxy_requests_completed_total"));
        assert!(body.contains("cyder_api_usage_facts_total"));
        assert!(body.contains("cyder_api_prometheus_scrapes_total{result=\"encode_error\"} 1"));
        upstream.shutdown().await;
    });
}
