use super::*;

use std::convert::Infallible;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use cyder_database::request_artifact::RequestArtifactRepository;
use cyder_domain::request_evidence::{ArtifactCaptureOutcome, ArtifactFailureCode};
use futures::StreamExt;
use tokio::sync::watch;

use crate::{
    config::SseResponseConfig,
    utils::sse::{SseBodyLimitCounter, SseParseError, SseParser},
};

#[test]
fn image_sse_event_cumulative_and_base64_expansion_limits_are_independent() {
    let raw_image = [0_u8, 1, 2, 3, 4, 5];
    let encoded = STANDARD.encode(raw_image);
    assert_eq!(raw_image.len(), 6);
    assert_eq!(
        encoded.len(),
        8,
        "base64 expansion must be budgeted on wire"
    );

    let event = format!("data:{encoded}\n\n");
    let exact_event_bytes = event.len();
    let framing = SseResponseConfig {
        line_limit_bytes: exact_event_bytes,
        event_limit_bytes: exact_event_bytes,
        buffer_limit_bytes: exact_event_bytes,
        frame_count_limit: 8,
        upstream_body_limit_bytes: exact_event_bytes * 2,
        downstream_body_limit_bytes: exact_event_bytes * 2,
    };
    let mut exact = SseParser::new(framing.clone());
    assert!(exact.feed(event.as_bytes()).unwrap().is_some());

    let mut event_plus_one = SseParser::new(SseResponseConfig {
        event_limit_bytes: exact_event_bytes - 1,
        ..framing.clone()
    });
    assert!(matches!(
        event_plus_one.feed(event.as_bytes()),
        Err(SseParseError::EventLimitExceeded {
            limit_bytes,
            observed_bytes
        }) if limit_bytes == exact_event_bytes - 1 && observed_bytes == exact_event_bytes
    ));

    let mut cumulative = SseBodyLimitCounter::new(exact_event_bytes * 2);
    assert!(cumulative.try_accept_unit(exact_event_bytes));
    assert!(cumulative.try_accept_unit(exact_event_bytes));
    assert!(!cumulative.try_accept_unit(exact_event_bytes));
    assert_eq!(cumulative.accepted_bytes(), exact_event_bytes * 2);
    assert!(cumulative.exceeded());

    let mut still_individually_valid = SseParser::new(framing);
    assert!(
        still_individually_valid
            .feed(event.as_bytes())
            .unwrap()
            .is_some()
    );
    assert!(
        still_individually_valid
            .feed(event.as_bytes())
            .unwrap()
            .is_some()
    );
}

struct HangingImageUpstream {
    base_url: String,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
    complete: watch::Sender<bool>,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

impl HangingImageUpstream {
    async fn spawn() -> Self {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let (complete, complete_rx) = watch::channel(false);
        let app = axum::Router::new().fallback(any({
            let captured = Arc::clone(&captured);
            let complete_rx = complete_rx.clone();
            move |request: Request<Body>| {
                let captured = Arc::clone(&captured);
                let mut complete_rx = complete_rx.clone();
                async move {
                    let (parts, request_body) = request.into_parts();
                    let request_body = axum::body::to_bytes(request_body, usize::MAX)
                        .await
                        .expect("hanging mock request body");
                    captured.lock().await.push(CapturedRequest {
                        method: parts.method,
                        path: parts.uri.path().to_owned(),
                        query: parts.uri.query().map(ToOwned::to_owned),
                        headers: parts.headers,
                        body: request_body,
                    });
                    let body = async_stream::stream! {
                        yield Ok::<Bytes, Infallible>(Bytes::from_static(
                            b"data: {\"type\":\"image_generation.preview\"}\n\n",
                        ));
                        while !*complete_rx.borrow() {
                            complete_rx.changed().await.unwrap();
                        }
                        yield Ok::<Bytes, Infallible>(Bytes::from_static(
                            b"data: {\"type\":\"image_generation.final_image\",\"id\":\"image-1\"}\n\ndata: {\"type\":\"image_generation.done\"}\n\n",
                        ));
                    };
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "text/event-stream")
                        .body(Body::from_stream(body))
                        .unwrap()
                }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            captured,
            complete,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    async fn request_count(&self) -> usize {
        self.captured.lock().await.len()
    }

    fn complete_requests(&self) {
        self.complete.send_replace(true);
    }

    async fn stop(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        tokio::time::timeout(Duration::from_secs(5), &mut self.task)
            .await
            .expect("hanging mock must stop after clients release their bodies")
            .unwrap();
    }
}

#[tokio::test]
async fn four_image_streams_hold_process_slots_slow_consumers_keep_them_and_fifth_is_503() {
    let upstream = HangingImageUpstream::spawn().await;
    let fixture = ImageRouterFixture::new(
        "image-four-plus-one.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;

    let mut held = Vec::new();
    for index in 0..4 {
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({
                    "model":fixture.requested_model,
                    "prompt":format!("held image {index}"),
                    "stream":true
                }),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        held.push((response, request_id));
    }
    assert_eq!(fixture.app_state.image_generation_admission().active(), 4);
    assert_eq!(upstream.request_count().await, 4);

    let (fifth, fifth_request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"must fail fast","stream":true}),
        )
        .await;
    let (status, body) = consume(fifth).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "image_capacity_unavailable");
    assert_eq!(upstream.request_count().await, 4);
    fixture
        .assert_native_terminal(&fifth_request_id, "IMAGE_GENERATION", "ERROR", false)
        .await;

    let (first, first_request_id) = held.remove(0);
    let mut slow_body = first.into_body().into_data_stream();
    let first_chunk = slow_body
        .next()
        .await
        .expect("first SSE chunk")
        .expect("readable first SSE chunk");
    assert!(!first_chunk.is_empty());
    assert_eq!(
        fixture.app_state.image_generation_admission().active(),
        4,
        "reading one chunk must not release a slow client's slot"
    );
    upstream.complete_requests();
    while let Some(chunk) = slow_body.next().await {
        chunk.expect("remaining first SSE chunks must be readable");
    }
    fixture
        .assert_native_terminal(&first_request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    for (response, request_id) in held {
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("held image response must complete");
        assert!(!body.is_empty());
        fixture
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
    }
    assert_eq!(fixture.app_state.image_generation_admission().active(), 0);

    let (recovered, recovered_request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"capacity recovered","stream":true}),
        )
        .await;
    assert_eq!(recovered.status(), StatusCode::OK);
    assert_eq!(upstream.request_count().await, 5);
    drop(recovered);
    assert_eq!(fixture.app_state.image_generation_admission().active(), 0);
    fixture
        .assert_native_terminal(&recovered_request_id, "IMAGE_GENERATION", "CANCELLED", true)
        .await;
    assert_eq!(
        upstream.request_count().await,
        5,
        "dropping the streaming body must cancel the dispatched request without retrying"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn artifact_writer_failure_preserves_image_response_and_persists_four_typed_failures() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"b64_json":"QVJUSUZBQ1Q="}],"usage":{"images":1}}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "image-artifact-unavailable.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.app_state.artifact_writer().close_and_drain().await;

    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"Artifact is evidence only"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let context =
        RequestArtifactRepository::get_record_context(fixture.app_state.database(), &request_id)
            .await
            .unwrap();
    assert_eq!(context.artifacts.len(), 4);
    for artifact in context.artifacts {
        assert_eq!(
            artifact.metadata.capture_outcome(),
            ArtifactCaptureOutcome::Failed
        );
        assert_eq!(
            artifact.metadata.failure_code,
            Some(ArtifactFailureCode::WriterUnavailable)
        );
    }
    let artifact = fixture.app_state.artifact_writer().runtime_snapshot();
    assert_eq!(artifact.active_stream_sessions, 0);
    assert_eq!(artifact.buffered_plaintext_bytes, 0);
    assert_eq!(artifact.buffered_stream_batch_bytes, 0);

    upstream.stop().await;
    fixture.close().await;
}
