use super::*;

use crate::logging::{StructuredEventLevel, TestEventObserver, downstream_protocol_name};
use cyder_domain::logical_model::CreateLogicalModelInput;

const COMPLETION_EVENT: &str = "proxy.request_completed";
const FORBIDDEN_OBSERVED_FIELDS: &[&str] = &[
    "request_path",
    "client_request_id",
    "requested_model",
    "public_model_identity",
    "source_base_url",
    "api_key_name",
    "logical_model_name",
    "model_name",
    "real_model_name",
    "provider_name",
    "provider_key",
    "description",
    "source_id",
    "upstream_source_id",
    "provider_key_id",
    "target_id",
    "error",
    "message",
    "attempt_id",
    "candidate_id",
    "route_id",
    "replay_id",
    "request_bundle_id",
];

fn response_request_id(response: &Response<Body>) -> String {
    assert_downstream_request_identity(response)
}

async fn response_body(response: Response<Body>, case_name: &str) -> Bytes {
    timeout(
        WAIT_TIMEOUT,
        axum::body::to_bytes(response.into_body(), usize::MAX),
    )
    .await
    .unwrap_or_else(|_| panic!("{case_name}: downstream Body timed out"))
    .unwrap_or_else(|error| panic!("{case_name}: downstream Body failed: {error}"))
}

async fn wait_for_completion(observer: &TestEventObserver) {
    timeout(WAIT_TIMEOUT, async {
        loop {
            if !observer.events_for(COMPLETION_EVENT).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("structured completion event should arrive before deadline");
}

fn assert_field_value(
    observer: &TestEventObserver,
    event_name: &str,
    field: &str,
    expected: &str,
    case_name: &str,
) {
    let events = observer.events_for(event_name);
    assert_eq!(events.len(), 1, "{case_name}: one {event_name}");
    assert_eq!(
        events[0].field(field),
        Some(expected),
        "{case_name}: {field}"
    );
}

fn assert_full_target_completion(
    observer: &TestEventObserver,
    request_id: &str,
    record: &RequestRecordRow,
    router: &RouterFixture,
    logical_model_id: Option<i64>,
    expected_status: RequestRecordStatus,
    expected_level: StructuredEventLevel,
    case_name: &str,
) {
    let events = observer.events_for(COMPLETION_EVENT);
    assert_eq!(events.len(), 1, "{case_name}: exactly one terminal event");
    let completion = &events[0];
    assert_eq!(
        completion.level, expected_level,
        "{case_name}: terminal level"
    );
    assert_eq!(
        completion.field("request_id"),
        Some(request_id),
        "{case_name}"
    );
    assert_eq!(
        record.request_id, request_id,
        "{case_name}: Record identity"
    );
    assert_eq!(record.status, expected_status, "{case_name}: Record status");
    assert_eq!(
        completion.field("request_status"),
        Some(expected_status.as_str()),
        "{case_name}: completion status"
    );
    assert_eq!(
        completion.field("downstream_protocol"),
        Some(downstream_protocol_name(record.downstream_protocol)),
        "{case_name}: protocol"
    );
    for (field, expected) in [
        ("api_key_id", router.downstream_api_key_id),
        ("provider_id", router.provider_id),
        ("model_id", router.model_id),
        ("provider_api_key_id", router.provider_key_id),
    ] {
        assert_eq!(
            completion.field(field),
            Some(expected.to_string().as_str()),
            "{case_name}: {field}"
        );
    }
    assert_eq!(completion.field("upstream_source_id"), None, "{case_name}");
    match logical_model_id {
        Some(logical_model_id) => assert_eq!(
            completion.field("logical_model_id"),
            Some(logical_model_id.to_string().as_str()),
            "{case_name}: Logical Model identity"
        ),
        None => assert_eq!(
            completion.field("logical_model_id"),
            None,
            "{case_name}: Direct execution must omit Logical Model identity"
        ),
    }
    assert!(
        completion
            .field("duration_ms")
            .and_then(|value| value.parse::<i64>().ok())
            .is_some_and(|value| value >= 0),
        "{case_name}: non-negative duration"
    );
    let unique_fields = completion
        .fields
        .iter()
        .map(|(key, _)| key)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        unique_fields.len(),
        completion.fields.len(),
        "{case_name}: terminal fields are unique"
    );
}

fn assert_observed_events_are_safe(
    observer: &TestEventObserver,
    router: &RouterFixture,
    upstream_base_url: &str,
    case_name: &str,
) {
    let rejected = observer.events_for("logging.structured_event_rejected");
    assert!(
        rejected.is_empty(),
        "{case_name}: strict structured events must satisfy their schemas: {rejected:?}"
    );
    let requested_model = router.requested_model();
    let forbidden_values = [
        router.downstream_key.as_str(),
        PROVIDER_SECRET,
        DIRECT_CLIENT_REQUEST_ID,
        router.provider_key.as_str(),
        router.provider_name.as_str(),
        router.model_name.as_str(),
        requested_model.as_str(),
        upstream_base_url,
        "baseline ping",
        "baseline pong",
        "baseline throttled",
    ];
    for event in observer.events() {
        assert!(
            ![
                "proxy.response_ready",
                "proxy.request_succeeded_debug",
                "proxy.stream_terminal_error",
            ]
            .contains(&event.event.as_str()),
            "{case_name}: retired event observed: {}",
            event.event
        );
        for (field, value) in &event.fields {
            assert!(
                !FORBIDDEN_OBSERVED_FIELDS.contains(&field.as_str()),
                "{case_name}: forbidden observed field {field} on {}",
                event.event
            );
            for marker in forbidden_values {
                assert!(
                    marker.is_empty() || !value.contains(marker),
                    "{case_name}: observed value leaked protected marker on {}.{field}",
                    event.event
                );
            }
        }
    }
}

#[test]
fn r81_observability_four_protocol_success_matrix() {
    for (protocol_name, fixture) in fixtures() {
        let case_name = format!("r81-observability-{protocol_name}-success");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let observer = TestEventObserver::default();

            let response = router
                .send_observed(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    observer.clone(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = response_request_id(&response);
            response_body(response, &case_name).await;
            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            wait_for_completion(&observer).await;
            assert_full_target_completion(
                &observer,
                &request_id,
                &record,
                &router,
                None,
                RequestRecordStatus::Success,
                StructuredEventLevel::Info,
                &case_name,
            );
            assert_observed_events_are_safe(&observer, &router, &upstream.base_url, &case_name);
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r81_observability_four_protocol_upstream_error_matrix() {
    for (protocol_name, fixture) in fixtures() {
        let case_name = format!("r81-observability-{protocol_name}-upstream-error");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::from_u16(fixture.error.upstream_status)
                    .expect("fixture upstream status should be valid"),
                fixture.error.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let observer = TestEventObserver::default();

            let response = router
                .send_observed(
                    &fixture,
                    false,
                    &fixture.error.downstream_request,
                    observer.clone(),
                )
                .await;

            assert_eq!(
                response.status().as_u16(),
                fixture.error.downstream_status,
                "{case_name}"
            );
            let request_id = response_request_id(&response);
            response_body(response, &case_name).await;
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            wait_for_completion(&observer).await;
            assert_full_target_completion(
                &observer,
                &request_id,
                &record,
                &router,
                None,
                RequestRecordStatus::Error,
                StructuredEventLevel::Warning,
                &case_name,
            );
            assert_observed_events_are_safe(&observer, &router, &upstream.base_url, &case_name);
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r81_observability_four_protocol_streaming_cancellation_matrix() {
    for (protocol_name, fixture) in fixtures() {
        let case_name = format!("r81-observability-{protocol_name}-cancelled");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let dropped = Arc::new(DropSignal::default());
            let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
                first_event: fixture.cancellation.first_upstream_event.clone(),
                dropped: Arc::clone(&dropped),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let observer = TestEventObserver::default();
            let cancellation = ProxyCancellationContext::new();

            let response = router
                .send_observed_with_cancellation(
                    &fixture,
                    true,
                    &fixture.cancellation.downstream_request,
                    cancellation.clone(),
                    observer.clone(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            let request_id = response_request_id(&response);
            assert_eq!(
                observer.events_for(COMPLETION_EVENT).len(),
                0,
                "{case_name}: HTTP response readiness is not terminal"
            );
            let mut body = response.into_body().into_data_stream();
            let first_frame = timeout(WAIT_TIMEOUT, body.next())
                .await
                .expect("first downstream frame deadline")
                .expect("first downstream frame")
                .expect("first downstream frame should read");
            assert!(!first_frame.is_empty(), "{case_name}");
            cancellation.cancel_now("R8.1 observed client cancellation");
            drop(body);
            dropped.wait().await;
            let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
            wait_for_completion(&observer).await;
            assert_full_target_completion(
                &observer,
                &request_id,
                &record,
                &router,
                None,
                RequestRecordStatus::Cancelled,
                StructuredEventLevel::Info,
                &case_name,
            );
            assert_observed_events_are_safe(&observer, &router, &upstream.base_url, &case_name);
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r81_observability_early_rejections_preserve_identity_absence() {
    let (protocol_name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r81-observability-early-rejections",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let auth_observer = TestEventObserver::default();
            let auth_response = router
                .send_unauthenticated_observed(&fixture, auth_observer.clone())
                .await;
            assert_eq!(auth_response.status(), StatusCode::UNAUTHORIZED);
            let auth_request_id = response_request_id(&auth_response);
            response_body(auth_response, "authentication rejection").await;
            wait_for_completion(&auth_observer).await;
            let auth_completions = auth_observer.events_for(COMPLETION_EVENT);
            assert_eq!(auth_completions.len(), 1);
            let auth_completion = &auth_completions[0];
            assert_eq!(
                auth_completion.field("request_id"),
                Some(auth_request_id.as_str())
            );
            assert_eq!(
                auth_completion.field("downstream_protocol"),
                Some(protocol_name)
            );
            assert_eq!(auth_completion.field("stage"), Some("authentication"));
            assert_eq!(
                auth_completion.field("error_code"),
                Some("authentication_error")
            );
            for identity in [
                "api_key_id",
                "logical_model_id",
                "provider_id",
                "model_id",
                "upstream_source_id",
                "provider_api_key_id",
            ] {
                assert_eq!(auth_completion.field(identity), None, "auth: {identity}");
            }
            assert_field_value(
                &auth_observer,
                "auth.request_rejected",
                "request_id",
                &auth_request_id,
                "authentication rejection",
            );
            assert!(
                RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &auth_request_id,
                )
                .await
                .is_err(),
                "authentication rejection must not form Request Evidence"
            );

            let extractor_observer = TestEventObserver::default();
            let extractor_response = router
                .send_malformed_generation_body_observed(&fixture, extractor_observer.clone())
                .await;
            assert_eq!(extractor_response.status(), StatusCode::BAD_REQUEST);
            let extractor_request_id = response_request_id(&extractor_response);
            response_body(extractor_response, "extractor rejection").await;
            wait_for_completion(&extractor_observer).await;
            let extractor_completions = extractor_observer.events_for(COMPLETION_EVENT);
            assert_eq!(extractor_completions.len(), 1);
            assert_eq!(
                extractor_completions[0].field("request_id"),
                Some(extractor_request_id.as_str())
            );
            assert_eq!(extractor_completions[0].field("model_id"), None);
            assert_eq!(extractor_completions[0].field("provider_id"), None);
            assert_eq!(extractor_completions[0].field("upstream_source_id"), None);
            assert_ne!(auth_request_id, extractor_request_id);
            assert_observed_events_are_safe(
                &auth_observer,
                &router,
                &upstream.base_url,
                "authentication rejection",
            );
            assert_observed_events_are_safe(
                &extractor_observer,
                &router,
                &upstream.base_url,
                "extractor rejection",
            );
            assert!(upstream.requests().await.is_empty());
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r81_observability_provider_key_failure_keeps_target_and_omits_credential() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r81-observability-provider-key-failure",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            ProviderApiKeyRepository::update_metadata(
                &router.app_state.database(),
                router.provider_id,
                router.provider_key_id,
                &UpdateProviderApiKeyMetadata {
                    description: Some("disabled for R8.1 observation".to_string()),
                    is_enabled: false,
                },
            )
            .await
            .expect("provider key should disable");
            router
                .app_state
                .catalog()
                .invalidate_provider_api_keys(router.provider_id)
                .await
                .expect("provider key snapshot should invalidate");
            let observer = TestEventObserver::default();

            let response = router
                .send_observed(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    observer.clone(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let request_id = response_request_id(&response);
            response_body(response, "provider key failure").await;
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            wait_for_completion(&observer).await;
            let completions = observer.events_for(COMPLETION_EVENT);
            assert_eq!(completions.len(), 1);
            let completion = &completions[0];
            assert_eq!(completion.field("request_id"), Some(request_id.as_str()));
            assert_eq!(
                completion.field("api_key_id"),
                Some(router.downstream_api_key_id.to_string().as_str())
            );
            assert_eq!(completion.field("provider_id"), None);
            assert_eq!(completion.field("model_id"), None);
            assert_eq!(completion.field("upstream_source_id"), None);
            assert_eq!(completion.field("provider_api_key_id"), None);
            assert_eq!(record.provider_key_id, None);
            assert_eq!(record.request_id, request_id);
            assert!(upstream.requests().await.is_empty());
            assert_observed_events_are_safe(
                &observer,
                &router,
                &upstream.base_url,
                "provider key failure",
            );
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r81_observability_logical_and_direct_identities_are_distinct() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r81-observability-logical-identity",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let logical = router
                .app_state
                .admin()
                .logical_model
                .create(CreateLogicalModelInput {
                    name: "r81-observed-logical".to_string(),
                    description: Some("R8.1 observed Logical Model".to_string()),
                    target_model_id: router.model_id,
                    is_enabled: true,
                })
                .await
                .expect("Logical Model should create");
            let observer = TestEventObserver::default();

            let response = router
                .send_requested_model_observed(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    "r81-observed-logical",
                    observer.clone(),
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK);
            let request_id = response_request_id(&response);
            response_body(response, "Logical Model observation").await;
            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            wait_for_completion(&observer).await;
            assert_full_target_completion(
                &observer,
                &request_id,
                &record,
                &router,
                Some(logical.logical_model.id),
                RequestRecordStatus::Success,
                StructuredEventLevel::Info,
                "Logical Model observation",
            );
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, Some(router.model_id));
            assert_observed_events_are_safe(
                &observer,
                &router,
                &upstream.base_url,
                "Logical Model observation",
            );
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r81_observability_concurrent_requests_keep_observers_isolated() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case(
        "r81-observability-concurrent-isolation",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let first_observer = TestEventObserver::default();
            let second_observer = TestEventObserver::default();

            let (first_response, second_response) = tokio::join!(
                router.send_observed(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    first_observer.clone(),
                ),
                router.send_observed(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    second_observer.clone(),
                ),
            );
            let first_request_id = response_request_id(&first_response);
            let second_request_id = response_request_id(&second_response);
            assert_ne!(first_request_id, second_request_id);
            let (first_body, second_body) = tokio::join!(
                response_body(first_response, "first concurrent request"),
                response_body(second_response, "second concurrent request"),
            );
            assert!(!first_body.is_empty());
            assert!(!second_body.is_empty());
            wait_for_completion(&first_observer).await;
            wait_for_completion(&second_observer).await;
            let first_events = first_observer.events_for(COMPLETION_EVENT);
            let second_events = second_observer.events_for(COMPLETION_EVENT);
            assert_eq!(first_events.len(), 1);
            assert_eq!(second_events.len(), 1);
            assert_eq!(
                first_events[0].field("request_id"),
                Some(first_request_id.as_str())
            );
            assert_eq!(
                second_events[0].field("request_id"),
                Some(second_request_id.as_str())
            );
            assert!(
                first_observer
                    .events()
                    .iter()
                    .all(|event| event.field("request_id") != Some(second_request_id.as_str()))
            );
            assert!(
                second_observer
                    .events()
                    .iter()
                    .all(|event| event.field("request_id") != Some(first_request_id.as_str()))
            );
            assert_eq!(upstream.requests().await.len(), 2);
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r81_manager_mutation_event_is_post_commit_and_schema_minimal() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("OpenAI fixture");
    run_case("r81-manager-mutation-event", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let runner = router.app_state.admin().logical_model.mutation_runner();
        runner.drain_mutation_events();

        let created = router
            .app_state
            .admin()
            .logical_model
            .create(CreateLogicalModelInput {
                name: "r81-manager-event".to_string(),
                description: Some("must not enter the mutation event".to_string()),
                target_model_id: router.model_id,
                is_enabled: true,
            })
            .await
            .expect("Logical Model mutation should commit");
        let stored = cyder_database::logical_model::LogicalModelRepository::get_by_id(
            &router.app_state.database(),
            created.logical_model.id,
        )
        .await
        .expect("committed Logical Model should exist before event assertion");
        assert_eq!(stored.logical_model.id, created.logical_model.id);

        let events = runner.drain_mutation_events();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.event_name(), "manager.logical_model_created");
        for (field, expected) in [
            ("action", "create".to_string()),
            ("logical_model_id", created.logical_model.id.to_string()),
            ("model_id", router.model_id.to_string()),
            ("model_kind", "CHAT".to_string()),
            ("is_enabled", "true".to_string()),
            ("revision", created.logical_model.revision.to_string()),
        ] {
            assert!(
                event
                    .fields()
                    .iter()
                    .any(|candidate| candidate.key() == field && candidate.value() == expected)
            );
        }
        for forbidden in ["logical_model_name", "description", "target_model_id"] {
            assert!(event.fields().iter().all(|field| field.key() != forbidden));
        }
        upstream.shutdown().await;
    });
}
