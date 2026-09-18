use super::*;

use cyder_database::rate_card::RateCardV1Writer;
use cyder_domain::request_evidence::{
    DiagnosticDetailV5, TransformIssueDetailV3, TransformPhase, TransformSegmentSummaryDetailV3,
    TransformSemanticUnit,
};
use cyder_domain::{
    cost::{
        rate_card::{
            CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
            RateCardAggregateV1, RateCardRootV1, ValidatedPricingPayloadV1,
        },
        rating::{
            CostFactDraft, RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState, RatingEngineInput, RatingRequestOutcome, rate_cost_fact,
        },
    },
    enums::ModelKind,
};

fn r97_request_cost_pricing() -> ValidatedPricingPayloadV1 {
    ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemV1 {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos: 100,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    }],
                },
                tiers: Vec::new(),
            }),
            scheduled: None,
        },
    )
    .unwrap()
}

fn r97_request_cost_evidence(
    record: &RequestRecord,
    quantity: i64,
) -> (UsageFact, RatingContextSnapshot, CostFactDraft) {
    let pricing_at = record.timing().upstream_request_sent_at.unwrap();
    let channel_api = record
        .target()
        .and_then(|target| target.channel_api.as_ref())
        .expect("rated request fixture must select a channel API")
        .identity();
    let currency = CurrencyCode::parse("USD").unwrap();
    let pricing = r97_request_cost_pricing();
    let context = RatingContextSnapshot::try_new(
        pricing_at,
        channel_api,
        Some(RateCardBindingSnapshot::try_new(301, 0, 97_901).unwrap()),
        Some(
            RateCardVersionSnapshot::try_new(
                97_901,
                97_902,
                1,
                ModelKind::Chat,
                currency.clone(),
                100,
                pricing,
            )
            .unwrap(),
        ),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    observation
        .observe_meter(
            UsageMeter::TokenUncachedInput,
            quantity,
            UsageEvidenceSource::ProviderReported,
        )
        .unwrap();
    let usage = UsageFact::freeze(observation, UsageFinality::Final)
        .unwrap()
        .fact;
    let cost = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &usage,
        context: Some(&context),
    })
    .unwrap();
    (usage, context, cost)
}

async fn insert_fatal_transform_record(
    app_state: &Arc<AppState>,
    request_id: &str,
    received_at: i64,
) {
    let record = success_record_fixture(request_id, received_at);
    let mut diagnostics = DiagnosticCollectorV5::new(record.request_id().clone());
    diagnostics
        .record_transform_segment(
            ExecutionStage::UpstreamResponse,
            5,
            TransformSegmentV3::NonStreamResponse,
            vec![
                DiagnosticDetailV5::TransformIssueGrouped(TransformIssueDetailV3 {
                    segment: TransformSegmentV3::NonStreamResponse,
                    phase: TransformPhase::ResponseDecode,
                    semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                    outcome: TransformOutcomeKind::FatalError,
                    action: TransformAction::Terminate,
                    reason_code: TransformReasonCode::SourceDecodeFailed,
                    occurrence_count: 1,
                    first_internal_sequence: 1,
                    failure_origin: Some(TransformFailureOrigin::UpstreamPayload),
                }),
                DiagnosticDetailV5::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
                    segment: TransformSegmentV3::NonStreamResponse,
                    total_fact_count: 1,
                    internal_retained_count: 1,
                    internal_dropped_count: 0,
                    issue_group_retained_count: 1,
                    omitted_fatal_issue_fact_count: 0,
                    omitted_reject_issue_fact_count: 0,
                    omitted_major_loss_issue_fact_count: 0,
                    omitted_observation_degraded_issue_fact_count: 0,
                    omitted_minor_loss_issue_fact_count: 0,
                    passthrough_count: 0,
                    lossless_count: 0,
                    controlled_loss_minor_count: 0,
                    controlled_loss_major_count: 0,
                    explicit_reject_count: 0,
                    fatal_error_count: 1,
                    observation_degraded_count: 0,
                    highest_outcome: TransformOutcomeKind::FatalError,
                }),
            ],
        )
        .expect("fatal Transform fixture should be valid");
    let envelope = current_envelope(record, diagnostics.into_events(), Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("fatal Transform envelope should persist");
}

#[test]
fn query_params_map_every_typed_filter_and_reject_retired_shapes() {
    let params: RequestRecordQueryParams = serde_json::from_value(json!({
        "request_id": "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        "client_request_id": "client-id",
        "api_key_id": 1,
        "provider_id": 2,
        "model_id": 3,
        "channel_type": "OPENAI",
        "api_id": "chat_completions",
        "provider_credential_id": 5,
        "logical_model_id": 6,
        "requested_model_namespace": "LOGICAL",
        "requested_model_variant": "SUFFIX",
        "operation": "GENERATION",
        "status": "ERROR",
        "stream_mode": "STREAMING",
        "downstream_protocol": "RESPONSES",
        "upstream_protocol": "ANTHROPIC",
        "upstream_protocol_is_null": false,
        "terminal_stage": "upstream_response",
        "visibility": "body_started",
        "error_code": "upstream_service_error",
        "received_at_from": 10,
        "received_at_to": 20,
        "total_duration_ms_min": 30,
        "total_duration_ms_max": 40,
        "known_token_lower_bound_min": 50,
        "known_token_lower_bound_max": 60,
        "transform_outcome": "FAILED",
        "transform_segment": "STREAM_RESPONSE",
        "transform_issue_outcome": "FAILED",
        "transform_action": "TERMINATE",
        "transform_reason_code": "SOURCE_DECODE_FAILED",
        "transform_failure_origin": "UPSTREAM_PAYLOAD",
        "transform_failure_origin_is_null": false,
        "cursor": "opaque",
        "limit": 90
    }))
    .expect("typed request record query should deserialize");
    let query = RequestRecordListInput::try_from(params).expect("query should map");
    let filters = query.filters;
    assert_eq!(
        filters.request_id.as_deref(),
        Some("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")
    );
    assert_eq!(filters.client_request_id.as_deref(), Some("client-id"));
    assert_eq!(filters.api_key_id, Some(1));
    assert_eq!(filters.provider_id, Some(2));
    assert_eq!(filters.model_id, Some(3));
    assert_eq!(
        filters.channel_type,
        Some(cyder_domain::channel::ChannelType::Openai)
    );
    assert_eq!(
        filters.api_id,
        Some(cyder_domain::channel::ChannelApiId::ChatCompletions)
    );
    assert_eq!(filters.provider_credential_id, Some(5));
    assert_eq!(filters.logical_model_id, Some(6));
    assert_eq!(
        filters.requested_model_namespace,
        Some(RequestedModelNamespace::Logical)
    );
    assert_eq!(
        filters.requested_model_variant,
        Some(RequestedModelVariant::Suffix)
    );
    assert_eq!(filters.operation, Some(RequestOperation::Generation));
    assert_eq!(filters.status, Some(RequestRecordStatus::Error));
    assert_eq!(filters.stream_mode, Some(RequestStreamMode::Streaming));
    assert_eq!(
        filters.downstream_protocol,
        Some(DownstreamProtocol::Responses)
    );
    assert_eq!(filters.upstream_protocol, Some(UpstreamProtocol::Anthropic));
    assert_eq!(filters.upstream_protocol_is_null, Some(false));
    assert_eq!(
        filters.terminal_stage,
        Some(ExecutionStage::UpstreamResponse)
    );
    assert_eq!(filters.visibility, Some(ResponseVisibility::BodyStarted));
    assert_eq!(
        filters.error_code,
        Some(ProxyErrorCode::UpstreamServiceError)
    );
    assert_eq!(
        (filters.received_at_from, filters.received_at_to),
        (Some(10), Some(20))
    );
    assert_eq!(
        (filters.total_duration_ms_min, filters.total_duration_ms_max),
        (Some(30), Some(40))
    );
    assert_eq!(
        (
            filters.known_token_lower_bound_min,
            filters.known_token_lower_bound_max,
        ),
        (Some(50), Some(60))
    );
    assert_eq!(
        filters.transform_outcome,
        Some(cyder_domain::request_evidence::TransformProjectionOutcome::Failed)
    );
    assert_eq!(
        filters.transform_segment,
        Some(TransformSegmentV3::StreamResponse)
    );
    assert_eq!(
        filters.transform_issue_outcome,
        Some(cyder_domain::request_evidence::TransformProjectionOutcome::Failed)
    );
    assert_eq!(filters.transform_action, Some(TransformAction::Terminate));
    assert_eq!(
        filters.transform_reason_code,
        Some(TransformReasonCode::SourceDecodeFailed)
    );
    assert_eq!(
        filters.transform_failure_origin,
        Some(TransformFailureOrigin::UpstreamPayload)
    );
    assert_eq!(filters.transform_failure_origin_is_null, Some(false));
    assert_eq!(query.cursor.as_deref(), Some("opaque"));
    assert_eq!(query.limit, Some(90));

    let numbered: RequestRecordQueryParams = serde_json::from_value(json!({
        "page": 2,
        "page_size": 25,
        "snapshot_at": 1_700_000_000_000_i64
    }))
    .unwrap();
    let numbered = RequestRecordListInput::try_from(numbered).unwrap();
    assert_eq!(numbered.page, Some(2));
    assert_eq!(numbered.page_size, Some(25));
    assert_eq!(numbered.snapshot_at, Some(1_700_000_000_000));

    for retired in [
        json!({"search": "request"}),
        json!({"estimated_cost_nanos_min": 70}),
        json!({"estimated_cost_nanos_max": 80}),
        json!({"total_tokens_min": 50}),
        json!({"total_tokens_max": 60}),
        json!({"unknown": true}),
    ] {
        assert!(serde_json::from_value::<RequestRecordQueryParams>(retired).is_err());
    }
    let invalid_request_id: RequestRecordQueryParams =
        serde_json::from_value(json!({"request_id": "not-a-uuid"})).unwrap();
    assert!(RequestRecordListInput::try_from(invalid_request_id).is_err());
}
#[tokio::test]
async fn http_list_uses_stable_keyset_and_excludes_detail_only_fields() {
    let database = TestDatabase::new_sqlite_default("request-record-controller-list.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let received_at = 1_700_000_000_000;
    for request_id in [
        "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
        "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
        "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
    ] {
        RequestRecordRepository::insert(
            &app_state.database(),
            &success_record_fixture(request_id, received_at),
        )
        .await
        .expect("controller fixture should insert");
    }

    let first = send(&app_state, "/request-records?limit=2").await;
    assert_eq!(first.status(), StatusCode::OK);
    let first = json_body(first).await;
    assert_eq!(first["code"], 0);
    assert!(first["data"].get("total").is_none());
    assert!(first["data"].get("page").is_none());
    assert!(first["data"].get("page_size").is_none());
    assert!(first["data"].get("list").is_none());
    assert_eq!(first["data"]["items"].as_array().unwrap().len(), 2);
    let cursor = first["data"]["next_cursor"]
        .as_str()
        .expect("first page should have cursor");
    let item = &first["data"]["items"][0];
    assert!(item.get("id").is_none());
    assert!(item.get("record_id").is_none());
    assert!(item["request"].get("downstream_request_url").is_none());
    assert!(item["target"]["channel_api"].get("actual_url").is_none());
    assert!(item["timing"].get("persisted_at").is_none());
    assert!(
        item["timing"]
            .get("upstream_request_sent_after_ms")
            .is_none()
    );
    assert!(item["outcome"].get("error_summary").is_none());
    assert_eq!(
        item["requested_model"],
        json!({
            "namespace": "DIRECT",
            "variant": "BASE",
            "full_name": "gateway-model",
            "base_name": "gateway-model",
            "suffix": null,
        })
    );
    assert!(item["logical_model"].is_null());
    assert_eq!(item["outcome"]["actual_response_mode"], "NON_STREAMING");
    assert_eq!(item["outcome"]["downstream_http_status"], 200);
    assert!(item["timing"]["first_token_after_ms"].is_null());
    assert_eq!(
        item["usage"],
        json!({
            "fact_present": true,
            "billability": "BILLABLE",
            "completeness": "PARTIAL",
            "finality": "FINAL",
            "total_input_tokens": null,
            "cache_read_input_tokens": null,
            "output_tokens": null,
            "observed_total_tokens": null,
            "known_token_lower_bound": 0,
            "token_usage_gap": true,
        })
    );
    assert!(item.get("usage_summary").is_none());
    assert!(item.get("cost_summary").is_none());

    assert_eq!(
        send(
            &app_state,
            &format!("/request-records?limit=2&cursor={cursor}&status=ERROR"),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(&app_state, "/request-records?cursor=not-base64")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );

    let second = send(
        &app_state,
        &format!("/request-records?limit=2&cursor={cursor}"),
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    let second = json_body(second).await;
    assert_eq!(second["data"]["items"].as_array().unwrap().len(), 1);
    assert!(second["data"]["next_cursor"].is_null());
    let ids = first["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["data"]["items"].as_array().unwrap())
        .map(|item| item["identity"]["request_id"].as_str().unwrap())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 3);

    for uri in [
        "/request-records?limit=0",
        "/request-records?limit=201",
        "/request-records?search=retired",
    ] {
        assert_eq!(
            send(&app_state, uri).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn r97_numbered_list_binds_each_cost_summary_and_preserves_cursor_mode() {
    let database = TestDatabase::new_sqlite_default("r97-request-record-cost-page.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let root = RateCardRootV1 {
        id: 97_901,
        name_key: "r97-request-cost".to_string(),
        name: "R97 Request Cost".to_string(),
        description: None,
        model_kind: ModelKind::Chat,
        currency_code: CurrencyCode::parse("USD").unwrap(),
        archived_at: None,
        revision: 0,
        created_at: 100,
        updated_at: 100,
    };
    let plan = RateCardAggregateV1 {
        root: root.clone(),
        versions: Vec::new(),
    }
    .plan_version(0, 97_902, 100, r97_request_cost_pricing(), 100)
    .unwrap();
    RateCardV1Writer::create_root_with_version(&database, root, plan)
        .await
        .expect("Rate Card fixture should persist atomically");

    let fixtures = [
        (
            "97000000-0000-4000-8000-000000000001",
            1_700_970_000_001,
            Some(1),
        ),
        (
            "97000000-0000-4000-8000-000000000002",
            1_700_970_000_002,
            Some(2),
        ),
        (
            "97000000-0000-4000-8000-000000000003",
            1_700_970_000_003,
            None,
        ),
    ];
    for (request_id, received_at, cost) in fixtures {
        let record = if cost.is_some() {
            success_record_fixture(request_id, received_at)
        } else {
            models_list_record_fixture(request_id, received_at)
        };
        let envelope = if let Some(quantity) = cost {
            let (usage, context, cost) = r97_request_cost_evidence(&record, quantity);
            EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
                request_record: record,
                usage_fact: Some(usage),
                billing_context: None,
                rating_context: Some(context),
                initial_cost_fact: Some(cost),
                usd_initial_capture: None,
                terminal_credit: None,
                diagnostic_events: Vec::new(),
                artifact_initial_manifests: Vec::new(),
            })
        } else {
            terminal_envelope_fixture(record)
        }
        .expect("RequestRecord cost envelope should be valid");
        RequestRecordRepository::persist_envelope(&database, &envelope)
            .await
            .expect("RequestRecord and matching CostFact should persist atomically");
    }

    let app_state = create_test_app_state(database.clone()).await;

    let numbered = send(&app_state, "/request-records?page=1&page_size=10").await;
    assert_eq!(numbered.status(), StatusCode::OK);
    let numbered = json_body(numbered).await;
    assert_eq!(numbered["data"]["page"], 1);
    assert_eq!(numbered["data"]["page_size"], 10);
    assert_eq!(numbered["data"]["total"], 3);
    assert!(numbered["data"]["snapshot_at"].as_i64().is_some());
    let items = numbered["data"]["items"].as_array().unwrap();
    for (request_id, expected_amount) in [
        ("97000000-0000-4000-8000-000000000001", Some(100)),
        ("97000000-0000-4000-8000-000000000002", Some(200)),
        ("97000000-0000-4000-8000-000000000003", None),
    ] {
        let item = items
            .iter()
            .find(|item| item["identity"]["request_id"] == request_id)
            .expect("each RequestRecord should appear exactly once");
        if let Some(amount_picos) = expected_amount {
            assert_eq!(
                item["cost"],
                json!({
                    "status": "PARTIALLY_RATED",
                    "currency": "USD",
                    "amount_picos": amount_picos,
                    "settled": false
                }),
                "cost summary must remain bound by request_record_id"
            );
        } else {
            assert!(item["cost"].is_null());
        }
    }

    let cursor = send(&app_state, "/request-records?limit=2").await;
    assert_eq!(cursor.status(), StatusCode::OK);
    assert!(
        json_body(cursor).await["data"]["next_cursor"]
            .as_str()
            .is_some()
    );
    for uri in [
        "/request-records?page=1&cursor=opaque",
        "/request-records?page=0&page_size=20",
        "/request-records?page=1&page_size=0",
        "/request-records?page=1&page_size=201",
        "/request-records?page=1&page_size=20&snapshot_at=-1",
        "/request-records?page=9223372036854775807&page_size=200",
    ] {
        assert_eq!(
            send(&app_state, uri).await.status(),
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn http_transform_filters_are_typed_composable_half_open_and_cursor_bound() {
    let database =
        TestDatabase::new_sqlite_default("request-record-transform-filters.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let first_id = "84070000-0000-4000-8000-000000000001";
    let second_id = "84070000-0000-4000-8000-000000000002";
    let first_at = 1_700_840_700_001_i64;
    let second_at = first_at + 1;
    insert_fatal_transform_record(&app_state, first_id, first_at).await;
    insert_fatal_transform_record(&app_state, second_id, second_at).await;

    for uri in [
        "/request-records?transform_outcome=FAILED",
        "/request-records?transform_segment=NON_STREAM_RESPONSE&transform_outcome=FAILED",
        "/request-records?transform_issue_outcome=FAILED",
        "/request-records?transform_action=TERMINATE",
        "/request-records?transform_reason_code=SOURCE_DECODE_FAILED",
        "/request-records?transform_failure_origin=UPSTREAM_PAYLOAD",
        "/request-records?upstream_protocol_is_null=false",
        "/request-records?transform_failure_origin_is_null=false",
        "/request-records?downstream_protocol=OPENAI&upstream_protocol=OPENAI&transform_segment=NON_STREAM_RESPONSE&transform_issue_outcome=FAILED&transform_action=TERMINATE&transform_reason_code=SOURCE_DECODE_FAILED&transform_failure_origin=UPSTREAM_PAYLOAD",
    ] {
        let response = send(&app_state, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "URI {uri}");
        let body = json_body(response).await;
        let items = body["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "URI {uri}");
        assert!(items.iter().all(|item| {
            item.get("diagnostics").is_none()
                && item.get("transform_context").is_none()
                && item.get("diagnostic_events").is_none()
        }));
    }

    let half_open = send(
        &app_state,
        &format!(
            "/request-records?received_at_from={first_at}&received_at_to={second_at}&transform_outcome=FAILED"
        ),
    )
    .await;
    assert_eq!(half_open.status(), StatusCode::OK);
    let half_open = json_body(half_open).await;
    assert_eq!(half_open["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        half_open["data"]["items"][0]["identity"]["request_id"],
        first_id
    );

    let first = send(
        &app_state,
        "/request-records?transform_outcome=FAILED&limit=1",
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let first = json_body(first).await;
    let cursor = first["data"]["next_cursor"].as_str().unwrap();
    let second = send(
        &app_state,
        &format!("/request-records?transform_outcome=FAILED&limit=1&cursor={cursor}"),
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    let second = json_body(second).await;
    assert_eq!(second["data"]["items"].as_array().unwrap().len(), 1);
    assert!(second["data"]["next_cursor"].is_null());

    for mutation in [
        "transform_outcome=EXPLICIT_REJECT",
        "transform_outcome=FAILED&transform_segment=NON_STREAM_RESPONSE",
        "transform_outcome=FAILED&transform_issue_outcome=FAILED",
        "transform_outcome=FAILED&transform_action=TERMINATE",
        "transform_outcome=FAILED&transform_reason_code=SOURCE_DECODE_FAILED",
        "transform_outcome=FAILED&transform_failure_origin=UPSTREAM_PAYLOAD",
    ] {
        assert_eq!(
            send(
                &app_state,
                &format!("/request-records?limit=1&cursor={cursor}&{mutation}"),
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST,
            "cursor mutation {mutation}"
        );
    }

    for invalid in [
        "/request-records?transform_issue_outcome=LOSSLESS",
        "/request-records?transform_issue_outcome=PASSTHROUGH",
        "/request-records?transform_outcome=fatal_error",
        "/request-records?transform_segment=response",
        "/request-records?transform_unknown=FAILED",
    ] {
        assert_eq!(
            send(&app_state, invalid).await.status(),
            StatusCode::BAD_REQUEST,
            "invalid URI {invalid}"
        );
    }
    let no_match = send(
        &app_state,
        "/request-records?transform_failure_origin=TARGET_CAPABILITY",
    )
    .await;
    assert_eq!(no_match.status(), StatusCode::OK);
    assert!(
        json_body(no_match).await["data"]["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    for uri in [
        "/request-records?upstream_protocol_is_null=true",
        "/request-records?transform_failure_origin_is_null=true",
    ] {
        let response = send(&app_state, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "URI {uri}");
        assert!(
            json_body(response).await["data"]["items"]
                .as_array()
                .unwrap()
                .is_empty(),
            "URI {uri}"
        );
    }
    for uri in [
        "/request-records?upstream_protocol=OPENAI&upstream_protocol_is_null=true",
        "/request-records?transform_failure_origin=UPSTREAM_PAYLOAD&transform_failure_origin_is_null=true",
    ] {
        assert_eq!(
            send(&app_state, uri).await.status(),
            StatusCode::BAD_REQUEST,
            "URI {uri}"
        );
    }
}
#[tokio::test]
async fn http_usage_fact_contract_and_known_lower_bound_filter_are_exact() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-usage-fact.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "4a1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let record = success_record_fixture(request_id, 1_700_000_000_400);
    let envelope = current_envelope(
        record,
        Vec::new(),
        Vec::new(),
        Some(complete_openai_usage_fact()),
    );
    RequestRecordRepository::persist_envelope(&app_state.database(), &envelope)
        .await
        .expect("UsageFact controller fixture should persist");

    let list = send(
        &app_state,
        "/request-records?known_token_lower_bound_min=15&known_token_lower_bound_max=15",
    )
    .await;
    assert_eq!(list.status(), StatusCode::OK);
    let list = json_body(list).await;
    let items = list["data"]["items"]
        .as_array()
        .expect("UsageFact list items should be an array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["identity"]["request_id"], request_id);
    assert_eq!(
        items[0]["usage"],
        json!({
            "fact_present": true,
            "billability": "BILLABLE",
            "completeness": "COMPLETE",
            "finality": "FINAL",
            "total_input_tokens": 10,
            "cache_read_input_tokens": 3,
            "output_tokens": 5,
            "observed_total_tokens": 15,
            "known_token_lower_bound": 15,
            "token_usage_gap": false,
        })
    );
    assert!(items[0].get("usage_summary").is_none());

    let detail = send(&app_state, &format!("/request-records/{request_id}")).await;
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = json_body(detail).await;
    assert_eq!(
        detail["data"]["usage_fact"],
        json!({
            "schema_version": 1,
            "billability": "BILLABLE",
            "completeness": "COMPLETE",
            "finality": "FINAL",
            "meters": {
                "token_uncached_input": {"quantity": 7, "source": "DERIVED_EXACT"},
                "token_cache_write": null,
                "token_cache_read": {"quantity": 3, "source": "PROVIDER_REPORTED"},
                "token_output": {"quantity": 5, "source": "PROVIDER_REPORTED"},
                "request_count": {"quantity": 1, "source": "DERIVED_EXACT"},
                "image_input_count": {"quantity": 0, "source": "DERIVED_EXACT"},
                "image_output_count": {"quantity": 0, "source": "DERIVED_EXACT"},
            },
            "details": {
                "reasoning_output_tokens": {"quantity": 2, "source": "PROVIDER_REPORTED"},
                "image_input_tokens": null,
                "image_output_tokens": null,
            },
            "derived": {
                "total_input_tokens": 10,
                "total_tokens": 15,
                "known_token_lower_bound": 15,
                "token_usage_gap": false,
            },
        })
    );
    assert!(detail["data"].get("usage_summary").is_none());

    let partial_request_id = "4b1cc9e5-12f7-45eb-a020-71a0b742fef4";
    let partial_record = success_record_fixture(partial_request_id, 1_700_000_000_401);
    let partial_envelope = current_envelope(
        partial_record,
        Vec::new(),
        Vec::new(),
        Some(partial_openai_usage_fact()),
    );
    RequestRecordRepository::persist_envelope(&app_state.database(), &partial_envelope)
        .await
        .expect("partial UsageFact controller fixture should persist");
    let partial = json_body(
        send(
            &app_state,
            &format!("/request-records/{partial_request_id}"),
        )
        .await,
    )
    .await;
    let partial = &partial["data"]["usage_fact"];
    assert_eq!(partial["completeness"], "PARTIAL");
    assert_eq!(partial["finality"], "NON_FINAL");
    assert_eq!(partial["meters"]["token_cache_write"], Value::Null);
    assert_eq!(
        partial["meters"]["token_cache_read"],
        json!({"quantity": null, "source": "UNAVAILABLE"})
    );
    assert_eq!(
        partial["details"]["reasoning_output_tokens"],
        json!({"quantity": null, "source": "UNAVAILABLE"})
    );
    assert_eq!(
        partial["derived"],
        json!({
            "total_input_tokens": null,
            "total_tokens": null,
            "known_token_lower_bound": 7,
            "token_usage_gap": true,
        })
    );

    let no_fact_request_id = "4c1cc9e5-12f7-45eb-a020-71a0b742fef4";
    RequestRecordRepository::insert(
        &app_state.database(),
        &models_list_record_fixture(no_fact_request_id, 1_700_000_000_402),
    )
    .await
    .expect("no-Fact list fixture should insert");
    let no_fact = json_body(
        send(
            &app_state,
            &format!("/request-records?request_id={no_fact_request_id}"),
        )
        .await,
    )
    .await;
    assert_eq!(
        no_fact["data"]["items"][0]["usage"],
        json!({
            "fact_present": false,
            "billability": null,
            "completeness": null,
            "finality": null,
            "total_input_tokens": null,
            "cache_read_input_tokens": null,
            "output_tokens": null,
            "observed_total_tokens": null,
            "known_token_lower_bound": null,
            "token_usage_gap": false,
        })
    );

    assert_eq!(
        send(
            &app_state,
            "/request-records?known_token_lower_bound_min=16"
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert!(
        json_body(
            send(
                &app_state,
                "/request-records?known_token_lower_bound_min=16"
            )
            .await
        )
        .await["data"]["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    for uri in [
        "/request-records?known_token_lower_bound_min=16&known_token_lower_bound_max=15",
        "/request-records?total_tokens_min=15",
        "/request-records?total_tokens_max=15",
    ] {
        assert_eq!(
            send(&app_state, uri).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn r54_http_record_logical_filters_and_immutable_identity_are_exact() {
    let database =
        TestDatabase::new_sqlite_default("r54-request-record-controller-logical.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    database
        .execute_unbounded_fixture_batch(
            r#"BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (54010, 54014, 'r54-current-provider', 'R5.4 Current Provider',
                0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, channel_type, config_structure_version,
                config_json, created_at
             ) VALUES (54014, 54010, 1, 'R5.4 Current Provider', TRUE, 'QUEUE',
                'OPENAI', 1, '{"base_url_override":null,"use_proxy":false}', 1);
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES (54011, 54010, 54015, 'r54-current-target', 'CHAT',
                'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES (54015, 54011, 54010, 1, 'r54-current-target', 'r54-upstream',
                TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind,
                description, revision, deleted_at, created_at, updated_at
             ) VALUES
                (54012, 54024, 'renamed-current-logical', 'CHAT', NULL, 9, NULL, 1, 1),
                (54013, 54025, 'deleted-current-logical', 'CHAT', NULL, 7, 2, 1, 2);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, created_at
             ) VALUES
                (54022, 54012, 4, 'historical-logical', 301, TRUE, 1),
                (54024, 54012, 9, 'renamed-current-logical', 54011, TRUE, 1),
                (54023, 54013, 2, 'deleted-snapshot', 301, TRUE, 1),
                (54025, 54013, 7, 'deleted-current-logical', 54011, TRUE, 1);
             COMMIT;"#,
        )
        .await;
    let persisted_patch = cyder_database::request_patch::RequestPatchVariantRepository::create(
        &database,
        &cyder_domain::request_patch::RequestPatchVariantInput {
            provider_id: 201,
            request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
            model_id: Some(301),
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                placement: cyder_domain::enums::RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: cyder_domain::enums::RequestPatchOperation::Set,
                value_json: Some(Some(json!(0.5))),
                description: None,
            }],
        },
    )
    .await
    .expect("Logical suffix fixture Patch should persist");
    let app_state = create_test_app_state(database.clone()).await;

    let mut live =
        success_record_fixture("54000000-0000-4000-8000-000000000201", 1_700_540_000_201)
            .into_input_for_test();
    live.requested_model_name = Some("historical-logical-fast".to_string());
    live.base_requested_model_name = Some("historical-logical".to_string());
    live.resolved_patch_suffix = Some("fast".to_string());
    live.logical_model = Some(
        LogicalModelSnapshot::try_new(54012, 54022, "historical-logical".to_string(), 4).unwrap(),
    );
    let target = live.target.as_mut().expect("live fixture has a target");
    let identity = target
        .channel_api
        .as_ref()
        .expect("live fixture has a selected API")
        .identity();
    let patch_variant = cyder_domain::request_patch::CatalogRequestPatchVariant {
        id: persisted_patch.variant.id,
        version_id: persisted_patch.variant.current_version_id,
        provider_id: persisted_patch.variant.provider_id,
        request_contract: persisted_patch.variant.request_contract,
        model_id: persisted_patch.variant.model_id,
        suffix: persisted_patch.variant.current_suffix.clone(),
        enabled: persisted_patch.variant.is_enabled,
        expose_in_models: persisted_patch.variant.expose_in_models,
        rules: persisted_patch
            .rules
            .iter()
            .enumerate()
            .map(
                |(ordinal, rule)| cyder_domain::request_patch::CatalogRequestPatchRule {
                    variant_id: persisted_patch.variant.id,
                    version_id: persisted_patch.variant.current_version_id,
                    ordinal: u16::try_from(ordinal).unwrap(),
                    placement: rule.placement,
                    target: rule.target.clone(),
                    operation: rule.operation,
                    value_json: rule.value_json.clone(),
                    description: rule.description.clone(),
                    created_at: rule.created_at,
                    updated_at: rule.updated_at,
                },
            )
            .collect(),
    };
    let patch = cyder_domain::request_evidence::FrozenRequestPatchSnapshot::capture(
        identity,
        &cyder_domain::request_patch::evaluate_request_patch_variants_for_channel(
            &[patch_variant],
            identity.provider_id(),
            identity.api().channel_type,
            identity.request_contract(),
            Some(identity.model_id()),
            Some("fast"),
        ),
    )
    .expect("Logical suffix fixture Patch snapshot should be valid");
    target.channel_api = Some(
        cyder_domain::request_evidence::SelectedChannelApiSnapshot::current_for_test(
            identity,
            cyder_domain::enums::DownstreamProtocol::Openai,
            Some(&cyder_domain::provider::ProviderCredentialSummary {
                id: 501,
                provider_id: 201,
                credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
                description: None,
                key_prefix: "sk-test".to_string(),
                key_last4: "test".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
            }),
            Some(patch),
        )
        .expect("Logical suffix fixture selected API should be valid"),
    );
    let live = cyder_domain::request_evidence::RequestRecord::try_new(live)
        .expect("live Logical RequestRecord should be valid");
    let live = current_envelope(live, Vec::new(), Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &live)
        .await
        .expect("live Logical RequestRecord should persist");

    let mut deleted =
        success_record_fixture("54000000-0000-4000-8000-000000000202", 1_700_540_000_202)
            .into_input_for_test();
    deleted.requested_model_name = Some("deleted-snapshot".to_string());
    deleted.base_requested_model_name = Some("deleted-snapshot".to_string());
    deleted.logical_model = Some(
        LogicalModelSnapshot::try_new(54013, 54023, "deleted-snapshot".to_string(), 2).unwrap(),
    );
    let deleted = cyder_domain::request_evidence::RequestRecord::try_new(deleted)
        .expect("deleted Logical RequestRecord should be valid");
    let deleted = current_envelope(deleted, Vec::new(), Vec::new(), None);
    RequestRecordRepository::persist_envelope(&app_state.database(), &deleted)
        .await
        .expect("deleted Logical RequestRecord should persist");

    let unresolved_id = "54000000-0000-4000-8000-000000000203";
    let mut unresolved =
        parse_error_record_fixture(unresolved_id, 1_700_540_000_203).into_input_for_test();
    unresolved.requested_model_name = Some("missing-logical".to_string());
    unresolved.base_requested_model_name = Some("missing-logical".to_string());
    let unresolved = cyder_domain::request_evidence::RequestRecord::try_new(unresolved)
        .expect("unresolved Logical RequestRecord should be valid");
    RequestRecordRepository::insert(&app_state.database(), &unresolved)
        .await
        .expect("unresolved Logical RequestRecord should persist");

    let live_list = json_body(
        send(
            &app_state,
            "/request-records?logical_model_id=54012&requested_model_namespace=LOGICAL&requested_model_variant=SUFFIX",
        )
        .await,
    )
    .await;
    let live_item = &live_list["data"]["items"][0];
    assert_eq!(
        live_item["requested_model"]["full_name"],
        "historical-logical-fast"
    );
    assert_eq!(live_item["requested_model"]["variant"], "SUFFIX");
    assert_eq!(
        live_item["logical_model"]["public_name"],
        "historical-logical"
    );
    assert_eq!(live_item["logical_model"]["version_no"], 4);
    assert_eq!(live_item["logical_model"]["exists"], true);
    assert!(!live_list.to_string().contains("renamed-current-logical"));

    let deleted_detail = json_body(
        send(
            &app_state,
            "/request-records/54000000-0000-4000-8000-000000000202",
        )
        .await,
    )
    .await;
    assert_eq!(
        deleted_detail["data"]["logical_model"],
        json!({
            "id": 54013,
            "version_id": 54023,
            "version_no": 2,
            "public_name": "deleted-snapshot",
            "exists": false,
        })
    );

    let unresolved_list = json_body(
        send(
            &app_state,
            "/request-records?request_id=54000000-0000-4000-8000-000000000203",
        )
        .await,
    )
    .await;
    assert_eq!(
        unresolved_list["data"]["items"][0]["requested_model"]["namespace"],
        "DIRECT"
    );
    assert!(unresolved_list["data"]["items"][0]["logical_model"].is_null());

    for uri in [
        "/request-records?logical_model_id=0",
        "/request-records?logical_model_id=54012&requested_model_namespace=DIRECT",
        "/request-records?logical_model_id=54012&requested_model_variant=UNKNOWN",
        "/request-records?requested_model_namespace=UNKNOWN&requested_model_variant=BASE",
        "/request-records?requested_model_namespace=INVALID",
    ] {
        let response = send(&app_state, uri).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(json_body(response).await["code"], 1001, "{uri}");
    }
}

#[tokio::test]
async fn http_detail_is_nested_uses_public_id_and_legacy_routes_are_absent() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-detail.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
    RequestRecordRepository::insert(
        &app_state.database(),
        &success_record_fixture(request_id, 1_700_000_000_500),
    )
    .await
    .expect("detail fixture should insert");

    let detail = send(&app_state, &format!("/request-records/{request_id}")).await;
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = json_body(detail).await;
    let data = &detail["data"];
    assert_eq!(
        data.as_object()
            .expect("detail should be an object")
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from([
            "api_key".to_string(),
            "evidence".to_string(),
            "identity".to_string(),
            "outcome".to_string(),
            "request".to_string(),
            "target".to_string(),
            "timing".to_string(),
            "upstream".to_string(),
            "usage_fact".to_string(),
            "requested_model".to_string(),
            "logical_model".to_string(),
        ])
    );
    assert_eq!(data["identity"]["request_id"], request_id);
    assert_eq!(data["requested_model"]["namespace"], "DIRECT");
    assert_eq!(data["requested_model"]["variant"], "BASE");
    assert!(data["logical_model"].is_null());
    assert!(data["identity"].get("record_id").is_none());
    assert!(data["identity"].get("id").is_none());
    assert!(data["request"].get("downstream_request_url").is_none());
    assert_eq!(data["upstream"]["request_target"]["truncated"], false);
    assert!(
        data["upstream"]["request_target"]["value"]
            .as_str()
            .unwrap()
            .contains("%5BREDACTED%5D")
    );
    assert_eq!(data["target"]["provider"]["id"], 201);
    assert_eq!(
        data["target"]["channel_api"]["provider_credential"]["id"],
        501
    );
    assert_eq!(data["timing"]["total_duration_ms"], 50);
    assert_eq!(data["outcome"]["actual_response_mode"], "NON_STREAMING");
    assert_eq!(data["outcome"]["downstream_http_status"], 200);
    assert_eq!(data["usage_fact"]["billability"], "BILLABLE");
    assert_eq!(data["usage_fact"]["completeness"], "PARTIAL");
    assert_eq!(data["usage_fact"]["finality"], "FINAL");
    assert!(data.get("usage_summary").is_none());

    let models_request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
    RequestRecordRepository::insert(
        &app_state.database(),
        &models_list_record_fixture(models_request_id, 1_700_000_000_800),
    )
    .await
    .expect("Models List detail fixture should insert");
    let models = send(&app_state, &format!("/request-records/{models_request_id}")).await;
    let models_status = models.status();
    let models = json_body(models).await;
    assert_eq!(models_status, StatusCode::OK, "{models}");
    assert_eq!(models["data"]["request"]["operation"], "MODELS_LIST");
    assert!(models["data"]["target"].is_null());
    assert_eq!(
        models["data"]["upstream"],
        json!({
            "protocol": null,
            "outcome": "NOT_DISPATCHED",
            "request_target": null,
            "http_status": null,
        })
    );
    assert!(models["data"]["usage_fact"].is_null());
    assert!(models["data"].get("usage_summary").is_none());
    assert!(models["data"].get("cost_summary").is_none());
    assert!(models["data"]["timing"]["upstream_request_sent_after_ms"].is_null());

    let error_request_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
    RequestRecordRepository::insert(
        &app_state.database(),
        &parse_error_record_fixture(error_request_id, 1_700_000_000_900),
    )
    .await
    .expect("error detail fixture should insert");
    let error = send(&app_state, &format!("/request-records/{error_request_id}")).await;
    assert_eq!(error.status(), StatusCode::OK);
    let error = json_body(error).await;
    assert_eq!(error["data"]["outcome"]["status"], "ERROR");
    assert_eq!(
        error["data"]["outcome"]["error_code"],
        "invalid_request_error"
    );
    assert_eq!(error["data"]["outcome"]["error_http_status"], 400);
    assert_eq!(
        error["data"]["outcome"]["error_summary"],
        "The request body is invalid."
    );
    assert!(error["data"]["target"].is_null());
    assert_eq!(
        error["data"]["upstream"],
        json!({
            "protocol": null,
            "outcome": "NOT_DISPATCHED",
            "request_target": null,
            "http_status": null,
        })
    );

    assert_eq!(
        send(&app_state, "/request-records/not-a-uuid")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            &app_state,
            "/request-records/6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    for legacy in ["/request_log/list", "/request_log/1"] {
        assert_eq!(
            send(&app_state, legacy).await.status(),
            StatusCode::NOT_FOUND
        );
    }
}
#[test]
fn manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-request-record.openapi.yaml"
    ))
    .expect("manager RequestRecord OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.9"));
    assert_eq!(
        document["x-cyder-diagnostics-event-limit"].as_u64(),
        Some(128)
    );

    for path in [
        "/ai/manager/api/request-evidence/runtime",
        "/ai/manager/api/request-artifacts/runtime",
        "/ai/manager/api/request-records",
        "/ai/manager/api/request-records/{request_id}",
        "/ai/manager/api/request-records/{request_id}/cost-facts",
        "/ai/manager/api/request-records/{request_id}/diagnostics",
        "/ai/manager/api/request-records/{request_id}/artifacts",
        "/ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content",
    ] {
        assert!(document["paths"][path]["get"].is_mapping());
    }
    let operation_count = document["paths"]
        .as_mapping()
        .unwrap()
        .values()
        .map(|path| {
            path.as_mapping()
                .unwrap()
                .keys()
                .filter_map(serde_yaml::Value::as_str)
                .filter(|method| matches!(*method, "get" | "post" | "put" | "delete"))
                .count()
        })
        .sum::<usize>();
    assert_eq!(operation_count, 8);
    let evidence_runtime_operation =
        &document["paths"]["/ai/manager/api/request-evidence/runtime"]["get"];
    assert_eq!(
        evidence_runtime_operation["operationId"].as_str(),
        Some("getRequestEvidenceRuntime")
    );
    assert!(evidence_runtime_operation.get("parameters").is_none());
    for status in ["200", "400", "401", "500", "503"] {
        assert!(evidence_runtime_operation["responses"][status].is_mapping());
    }
    let runtime = &document["components"]["schemas"]["RequestEvidenceRuntime"];
    assert_eq!(
        runtime["properties"]["evidence_schema_version"]["const"].as_u64(),
        Some(16)
    );
    assert_eq!(
        document["components"]["schemas"]["EvidenceGapReasonCounts"]["required"]
            .as_sequence()
            .unwrap()
            .len(),
        EvidenceGapReason::ALL.len()
    );
    let runtime_schema = serde_yaml::to_string(runtime).unwrap();
    for forbidden in [
        "request_id",
        "model_name",
        "endpoint_url",
        "base_url",
        "amount_picos",
        "recent_gaps",
        "raw_error",
    ] {
        assert!(!runtime_schema.contains(forbidden));
    }
    let cost_fact_operation =
        &document["paths"]["/ai/manager/api/request-records/{request_id}/cost-facts"]["get"];
    assert_eq!(
        cost_fact_operation["operationId"].as_str(),
        Some("getRequestRecordCostFacts")
    );
    assert!(cost_fact_operation.get("parameters").is_none());
    for status in ["200", "400", "401", "404", "500", "503"] {
        assert!(cost_fact_operation["responses"][status].is_mapping());
    }
    assert_eq!(
        document["components"]["schemas"]["CostFact"]["properties"]["schema_version"]["const"]
            .as_u64(),
        Some(2)
    );
    let cost_fact = &document["components"]["schemas"]["CostFact"];
    for required in ["billing_mode", "non_billable_reason"] {
        assert!(cost_fact["properties"][required].is_mapping());
    }
    for removed in ["trigger", "reason"] {
        assert!(cost_fact["properties"][removed].is_null());
    }
    for amount_owner in ["MoneyPicos", "CostFactLine"] {
        assert!(
            document["components"]["schemas"][amount_owner]["properties"]["amount_picos"]
                .is_mapping()
        );
    }
    assert_eq!(
        document["components"]["schemas"]["CostFact"]["properties"]["status"]["enum"]
            .as_sequence()
            .unwrap()
            .len(),
        5
    );
    assert!(document["components"]["schemas"]["CostFactView"]["properties"]["local"].is_mapping());
    assert!(
        document["components"]["schemas"]["CostFactView"]["properties"]["settlement"].is_mapping()
    );
    assert_eq!(
        document["components"]["schemas"]["CreditSettlement"]["properties"]["status"]["enum"]
            .as_sequence()
            .unwrap()
            .len(),
        3
    );
    for snapshot in [
        "RatingContextSnapshot",
        "RateCardBindingSnapshot",
        "RateCardVersionSnapshot",
    ] {
        assert!(document["components"]["schemas"][snapshot].is_mapping());
    }
    for child in ["CostFactLine", "CostFactIssue"] {
        assert!(document["components"]["schemas"][child].is_mapping());
    }
    for path in [
        "/ai/manager/api/cost",
        "/ai/manager/api/cost-catalog",
        "/ai/manager/api/request-records/{request_id}/cost-facts/bulk",
        "/ai/manager/api/request-records/{request_id}/cost-facts/override",
    ] {
        assert!(document["paths"][path].is_null());
    }
    let diagnostics_operation =
        &document["paths"]["/ai/manager/api/request-records/{request_id}/diagnostics"]["get"];
    assert_eq!(
        diagnostics_operation["operationId"].as_str(),
        Some("getRequestRecordDiagnostics")
    );
    assert!(diagnostics_operation.get("parameters").is_none());
    for status in ["200", "400", "401", "404", "500", "503"] {
        assert!(diagnostics_operation["responses"][status].is_mapping());
    }

    let metadata_operation =
        &document["paths"]["/ai/manager/api/request-records/{request_id}/artifacts"]["get"];
    assert_eq!(
        metadata_operation["operationId"].as_str(),
        Some("listRequestRecordArtifacts")
    );
    assert!(metadata_operation.get("parameters").is_none());
    assert_eq!(
            document["components"]["schemas"]["RequestArtifactList"]["properties"]
                ["artifacts"]["maxItems"]
                .as_u64(),
            Some(4)
        );
    assert_eq!(
            document["components"]["schemas"]["RequestArtifactList"]["properties"]
                ["artifact_schema_version"]["const"]
                .as_u64(),
            Some(4)
        );
    for field in ["actual_response_mode", "downstream_http_status"] {
        assert!(
            document["components"]["schemas"]["RequestArtifactList"]["properties"][field]
                .is_mapping()
        );
        assert!(
                document["components"]["schemas"]["RequestRecordListItem"]["properties"]["outcome"]
                    ["properties"][field]
                    .is_mapping()
            );
        assert!(
                document["components"]["schemas"]["RequestRecordDetail"]["properties"]
                    ["outcome"]["properties"][field]
                    .is_mapping()
            );
    }
    let metadata_schema =
        serde_yaml::to_string(&document["components"]["schemas"]["RequestArtifactMetadata"])
            .unwrap();
    for required in ["PARTIAL", "partial_reason", "BODY_LIMIT_EXCEEDED"] {
        assert!(metadata_schema.contains(required));
    }
    for forbidden in [
        "object_key",
        "absolute_path",
        "request_record_id",
        "record_id",
    ] {
        assert!(!metadata_schema.contains(forbidden));
    }
    for backend in ["LOCAL", "S3"] {
        assert!(metadata_schema.contains(backend));
    }

    let runtime_operation = &document["paths"]["/ai/manager/api/request-artifacts/runtime"]["get"];
    assert_eq!(
        runtime_operation["operationId"].as_str(),
        Some("getRequestArtifactRuntime")
    );
    assert!(runtime_operation.get("parameters").is_none());
    let runtime_schema = &document["components"]["schemas"]["RequestArtifactRuntime"];
    assert_eq!(
        runtime_schema["additionalProperties"].as_bool(),
        Some(false)
    );
    assert_eq!(
        runtime_schema["properties"]["artifact_schema_version"]["const"].as_u64(),
        Some(4)
    );
    assert_eq!(
        runtime_schema["properties"]["backend"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        ["LOCAL", "S3"]
    );
    let runtime_fields = runtime_schema["properties"]
        .as_mapping()
        .unwrap()
        .keys()
        .filter_map(serde_yaml::Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        runtime_fields,
        [
            "accepting",
            "artifact_schema_version",
            "backend",
            "backend_errors_by_class",
            "last_backend_error_class",
            "last_error_at",
            "last_recovery_at",
            "lifecycle",
        ]
        .into_iter()
        .collect()
    );
    let artifact_contract = serde_yaml::to_string(&serde_yaml::Value::Mapping(
        [
            (
                serde_yaml::Value::String("runtime".to_string()),
                runtime_schema.clone(),
            ),
            (
                serde_yaml::Value::String("metadata".to_string()),
                document["components"]["schemas"]["RequestArtifactMetadata"].clone(),
            ),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    for forbidden in [
        "endpoint_url",
        "bucket",
        "key_prefix",
        "object_key",
        "request_id",
        "credential",
        "secret_access_key",
        "presigned",
    ] {
        assert!(!artifact_contract.contains(forbidden));
    }

    let content_operation = &document["paths"]["/ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content"]
        ["get"];
    assert_eq!(
        content_operation["operationId"].as_str(),
        Some("getRequestRecordArtifactContent")
    );
    assert_eq!(
        content_operation["x-cyder-first-corrupt-read"].as_str(),
        Some("incomplete-200-then-future-1306")
    );
    assert_eq!(
        document["x-cyder-artifact-integrity-tail-bytes"].as_u64(),
        Some(65_536)
    );
    for status in ["200", "400", "401", "404", "406", "409", "416", "503"] {
        assert!(content_operation["responses"][status].is_mapping());
    }
    let binary_responses = &content_operation["responses"]["200"]["content"];
    for media_type in ["application/json", "text/plain", "application/octet-stream"] {
        assert_eq!(
            binary_responses[media_type]["schema"]["format"].as_str(),
            Some("binary")
        );
    }
    let response_headers = &content_operation["responses"]["200"]["headers"];
    assert_eq!(
        response_headers["Content-Encoding"]["schema"]["const"].as_str(),
        Some("gzip")
    );
    assert!(response_headers.get("Vary").is_none());
    assert!(response_headers.get("Accept-Ranges").is_none());
    let error_codes = content_operation["x-cyder-error-codes"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_u64)
        .collect::<Vec<_>>();
    for code in (1301..=1311).filter(|code| *code != 1310) {
        assert!(error_codes.contains(&code));
    }
    assert!(!error_codes.contains(&1310));
    assert_eq!(
        document["components"]["securitySchemes"]["managerAccessToken"]["scheme"].as_str(),
        Some("bearer")
    );

    let schemas = &document["components"]["schemas"];
    let list_parameters = document["paths"]["/ai/manager/api/request-records"]["get"]["parameters"]
        .as_sequence()
        .expect("RequestRecord list parameters should be an array")
        .iter()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    for required in [
        "known_token_lower_bound_min",
        "known_token_lower_bound_max",
        "logical_model_id",
        "requested_model_namespace",
        "requested_model_variant",
        "transform_outcome",
        "transform_segment",
        "transform_issue_outcome",
        "transform_action",
        "transform_reason_code",
        "transform_failure_origin",
    ] {
        assert!(list_parameters.contains(required));
    }
    for retired in [
        "estimated_cost_nanos_min",
        "estimated_cost_nanos_max",
        "total_tokens_min",
        "total_tokens_max",
    ] {
        assert!(!list_parameters.contains(retired));
    }
    for schema_name in ["RequestRecordListItem", "RequestRecordDetail"] {
        assert!(
            schemas[schema_name]["properties"]
                .get("cost_summary")
                .is_none()
        );
    }
    assert!(schemas.get("CostSummary").is_none());
    assert!(schemas.get("UsageSummary").is_none());
    assert_eq!(
        schemas["TransformDiagnosticOutcome"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        ["FAILED", "LOSSY", "EXACT"]
    );
    assert_eq!(
        schemas["TransformIssueOutcome"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        ["FAILED", "LOSSY"]
    );
    let list_description =
        document["paths"]["/ai/manager/api/request-records"]["get"]["description"]
            .as_str()
            .unwrap();
    assert!(list_description.contains("not embedded"));
    assert!(list_description.contains("immutable Diagnostic V4 facts"));
    assert_eq!(
        schemas["RequestRecordListItem"]["properties"]
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .filter(|field| field.contains("diagnostic") || field.contains("transform"))
            .count(),
        0
    );
    assert_eq!(
        schemas["RequestedModelNamespace"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        ["DIRECT", "LOGICAL", "UNKNOWN"]
    );
    assert_eq!(
        schemas["RequestedModelVariant"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        ["BASE", "SUFFIX", "UNKNOWN"]
    );
    for schema_name in ["RequestRecordListItem", "RequestRecordDetail"] {
        for field in ["requested_model", "logical_model", "target"] {
            assert!(schemas[schema_name]["properties"][field].is_mapping());
        }
        for retired in [
            "requested_model_name",
            "base_requested_model_name",
            "resolved_patch_suffix",
        ] {
            assert!(
                schemas[schema_name]["properties"]["request"]["properties"]
                    .get(retired)
                    .is_none()
            );
        }
    }
    assert_eq!(
        schemas["HistoricalLogicalModel"]["properties"]["exists"]["type"].as_str(),
        Some("boolean")
    );
    assert_eq!(
        schemas["RequestRecordListItem"]["properties"]["usage"]["$ref"].as_str(),
        Some("#/components/schemas/RequestRecordListUsage")
    );
    assert!(
        schemas["RequestRecordListItem"]["properties"]
            .get("usage_summary")
            .is_none()
    );
    assert!(
        schemas["RequestRecordDetail"]["properties"]
            .get("usage_summary")
            .is_none()
    );
    assert_eq!(
        schemas["UsageFact"]["properties"]["schema_version"]["const"],
        1
    );
    for (schema_name, fields) in [
        (
            "UsageMeters",
            &[
                "token_uncached_input",
                "token_cache_write",
                "token_cache_read",
                "token_output",
                "request_count",
                "image_input_count",
                "image_output_count",
            ][..],
        ),
        (
            "UsageDetails",
            &[
                "reasoning_output_tokens",
                "image_input_tokens",
                "image_output_tokens",
            ][..],
        ),
    ] {
        assert_eq!(schemas[schema_name]["additionalProperties"], false);
        assert_eq!(
            schemas[schema_name]["properties"]
                .as_mapping()
                .unwrap()
                .keys()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            fields.iter().copied().collect()
        );
    }
    let serialized_document = serde_yaml::to_string(&document).unwrap();
    for retired in [
        "estimated_cost",
        "cost_catalog",
        "cost_snapshot",
        "reported_cost",
        "reported_comparison",
        "source_id",
        "DAILY_BUDGET",
        "MONTHLY_BUDGET",
        "usage_summary",
        "total_tokens_min",
        "total_tokens_max",
    ] {
        assert!(!serialized_document.contains(retired));
    }
    let diagnostic_union = &schemas["RequestDiagnosticEvent"];
    assert_eq!(diagnostic_union["oneOf"].as_sequence().unwrap().len(), 19);
    assert_eq!(
        diagnostic_union["discriminator"]["propertyName"].as_str(),
        Some("kind")
    );
    assert_eq!(
        diagnostic_union["discriminator"]["mapping"]
            .as_mapping()
            .unwrap()
            .len(),
        19
    );
    let expected_kinds = [
        "CHANNEL_API_SELECTED",
        "CHANNEL_API_PLANNING_FAILED",
        "ACL_ALLOWED",
        "ACL_DENIED",
        "GOVERNANCE_ADMITTED",
        "GOVERNANCE_REJECTED",
        "GOVERNANCE_FAILED",
        "PROVIDER_KEY_SELECTED",
        "PROVIDER_KEY_SELECTION_FAILED",
        "PATCH_EVALUATED",
        "PATCH_LAYER",
        "PATCH_RULE_APPLIED",
        "PATCH_RULE_OVERRIDDEN",
        "PATCH_CONFLICT",
        "TRANSFORM_SEGMENT_SUMMARIZED",
        "TRANSFORM_ISSUE_GROUPED",
        "USAGE_OBSERVATION_DEGRADED",
        "BILLING_DECISION",
        "COLLECTION_TRUNCATED",
    ];
    let documented_kinds = schemas["DiagnosticEventKind"]["enum"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        documented_kinds,
        expected_kinds
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    );
    assert_eq!(
        schemas["DiagnosticScope"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "CHANNEL_API",
            "API_KEY_ACL",
            "API_KEY_GOVERNANCE",
            "PROVIDER_KEY",
            "REQUEST_PATCH",
            "TRANSFORM",
            "EVIDENCE",
            "USAGE",
            "BILLING",
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        schemas["TransformSegmentStatus"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "NOT_REACHED",
            "NOT_REQUIRED",
            "OBSERVED",
            "EVIDENCE_INCOMPLETE",
        ]
        .into_iter()
        .collect()
    );
    for (kind, event_schema, variant_schema, detail_schema) in [
        (
            "CHANNEL_API_SELECTED",
            "ChannelApiSelectedEvent",
            "ChannelApiSelectedVariant",
            "ChannelApiSelectedDetail",
        ),
        (
            "CHANNEL_API_PLANNING_FAILED",
            "ChannelApiPlanningFailedEvent",
            "ChannelApiPlanningFailedVariant",
            "ChannelApiPlanningFailedDetail",
        ),
        (
            "ACL_ALLOWED",
            "AclAllowedEvent",
            "AclAllowedVariant",
            "AclDecisionDetail",
        ),
        (
            "ACL_DENIED",
            "AclDeniedEvent",
            "AclDeniedVariant",
            "AclDecisionDetail",
        ),
        (
            "GOVERNANCE_ADMITTED",
            "GovernanceAdmittedEvent",
            "GovernanceAdmittedVariant",
            "EmptyDiagnosticDetail",
        ),
        (
            "GOVERNANCE_REJECTED",
            "GovernanceRejectedEvent",
            "GovernanceRejectedVariant",
            "GovernanceRejectedDetail",
        ),
        (
            "GOVERNANCE_FAILED",
            "GovernanceFailedEvent",
            "GovernanceFailedVariant",
            "GovernanceFailedDetail",
        ),
        (
            "PROVIDER_KEY_SELECTED",
            "ProviderKeySelectedEvent",
            "ProviderKeySelectedVariant",
            "ProviderKeySelectedDetail",
        ),
        (
            "PROVIDER_KEY_SELECTION_FAILED",
            "ProviderKeySelectionFailedEvent",
            "ProviderKeySelectionFailedVariant",
            "ProviderKeySelectionFailedDetail",
        ),
        (
            "PATCH_EVALUATED",
            "PatchEvaluatedEvent",
            "PatchEvaluatedVariant",
            "PatchEvaluatedDetail",
        ),
        (
            "PATCH_LAYER",
            "PatchLayerEvent",
            "PatchLayerVariant",
            "PatchLayerDetail",
        ),
        (
            "PATCH_RULE_APPLIED",
            "PatchRuleAppliedEvent",
            "PatchRuleAppliedVariant",
            "PatchRuleAppliedDetail",
        ),
        (
            "PATCH_RULE_OVERRIDDEN",
            "PatchRuleOverriddenEvent",
            "PatchRuleOverriddenVariant",
            "PatchRuleOverriddenDetail",
        ),
        (
            "PATCH_CONFLICT",
            "PatchConflictEvent",
            "PatchConflictVariant",
            "PatchConflictDetail",
        ),
        (
            "TRANSFORM_SEGMENT_SUMMARIZED",
            "TransformSegmentSummarizedEvent",
            "TransformSegmentSummarizedVariant",
            "TransformSegmentSummaryDetail",
        ),
        (
            "TRANSFORM_ISSUE_GROUPED",
            "TransformIssueGroupedEvent",
            "TransformIssueGroupedVariant",
            "TransformIssueDetail",
        ),
        (
            "USAGE_OBSERVATION_DEGRADED",
            "UsageObservationDegradedEvent",
            "UsageObservationDegradedVariant",
            "UsageObservationDegradedDetail",
        ),
        (
            "BILLING_DECISION",
            "BillingDecisionEvent",
            "BillingDecisionVariant",
            "BillingDecisionDetail",
        ),
        (
            "COLLECTION_TRUNCATED",
            "CollectionTruncatedEvent",
            "CollectionTruncatedVariant",
            "CollectionTruncatedDetail",
        ),
    ] {
        assert_eq!(
            diagnostic_union["discriminator"]["mapping"][kind].as_str(),
            Some(format!("#/components/schemas/{event_schema}").as_str())
        );
        assert_eq!(
            schemas[variant_schema]["properties"]["kind"]["const"].as_str(),
            Some(kind)
        );
        assert_eq!(
            schemas[variant_schema]["properties"]["detail"]["$ref"].as_str(),
            Some(format!("#/components/schemas/{detail_schema}").as_str())
        );
        assert_eq!(
            schemas[event_schema]["allOf"][1]["$ref"].as_str(),
            Some(format!("#/components/schemas/{variant_schema}").as_str())
        );
    }

    let timeline = &schemas["RequestDiagnosticTimeline"];
    assert_eq!(
        timeline["properties"]["diagnostics_schema_version"]["const"],
        4
    );
    assert_eq!(
        schemas["DiagnosticEventCommon"]["properties"]["event_schema_version"]["enum"],
        serde_yaml::to_value([4, 5]).unwrap()
    );
    assert_eq!(
        schemas["UsageObservationDegradedDetail"]["properties"]["affected_fields"]["items"]["$ref"]
            .as_str(),
        Some("#/components/schemas/UsageField")
    );
    assert_eq!(
        schemas["UsageField"]["enum"].as_sequence().unwrap().len(),
        10
    );
    assert_eq!(timeline["properties"]["event_count"]["maximum"], 128);
    assert_eq!(timeline["properties"]["events"]["maxItems"], 128);
    assert_eq!(
        schemas["ResponseTransformSegmentContext"]["oneOf"]
            .as_sequence()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        schemas["ResponseTransformSegmentContext"]["oneOf"][0]["properties"]["segment"]["type"],
        "null"
    );
    assert_eq!(
        schemas["ResponseTransformSegmentContext"]["oneOf"][0]["properties"]["status"]["const"],
        "NOT_REACHED"
    );
    let timeline_required = timeline["required"]
        .as_sequence()
        .unwrap()
        .iter()
        .filter_map(serde_yaml::Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        timeline_required,
        [
            "diagnostics_schema_version",
            "request_id",
            "event_count",
            "has_truncation",
            "transform_context",
            "events",
        ]
        .into_iter()
        .collect()
    );
    for field in [
        "provider_id",
        "request_contract",
        "applicability",
        "model_id",
        "suffix",
        "suffix_truncated",
        "suffix_original_bytes",
        "executable",
        "relevant_layer_count",
        "applied_count",
        "overridden_count",
        "conflict_count",
        "failure",
    ] {
        assert!(
            schemas["PatchEvaluatedDetail"]["required"]
                .as_sequence()
                .unwrap()
                .contains(&serde_yaml::Value::from(field)),
            "Patch evaluation must require {field}"
        );
    }
    for schema_name in [
        "DiagnosticEventCommon",
        "ChannelApiSelectedDetail",
        "ChannelApiPlanningFailedDetail",
        "AclDecisionDetail",
        "GovernanceRejectedDetail",
        "GovernanceFailedDetail",
        "ProviderKeySelectedDetail",
        "ProviderKeySelectionFailedDetail",
        "PatchEvaluatedDetail",
        "PatchLayerDetail",
        "PatchRuleCommon",
        "PatchConflictDetail",
        "TransformSegmentSummaryDetail",
        "TransformIssueDetail",
        "UsageObservationDegradedDetail",
        "RequestTransformSegmentContext",
        "ResponseTransformSegmentContext",
        "TransformContext",
        "CollectionTruncatedDetail",
        "RequestDiagnosticTimeline",
    ] {
        fn property_names(value: &serde_yaml::Value, names: &mut Vec<String>) {
            match value {
                serde_yaml::Value::Mapping(mapping) => {
                    if let Some(properties) = mapping
                        .get(serde_yaml::Value::String("properties".to_string()))
                        .and_then(serde_yaml::Value::as_mapping)
                    {
                        names.extend(
                            properties
                                .keys()
                                .filter_map(serde_yaml::Value::as_str)
                                .map(str::to_string),
                        );
                    }
                    for child in mapping.values() {
                        property_names(child, names);
                    }
                }
                serde_yaml::Value::Sequence(items) => {
                    for child in items {
                        property_names(child, names);
                    }
                }
                _ => {}
            }
        }
        let mut names = Vec::new();
        property_names(&schemas[schema_name], &mut names);
        for forbidden in [
            "event_id",
            "record_id",
            "secret",
            "value_json",
            "description",
            "raw_error",
            "free_form_context",
        ] {
            assert!(
                !names
                    .iter()
                    .any(|name| name.to_ascii_lowercase().contains(forbidden)),
                "{schema_name} documents forbidden field {forbidden}"
            );
        }
    }
    for schema_name in ["TransformSegmentSummaryDetail", "TransformIssueDetail"] {
        let property_names = schemas[schema_name]["properties"]
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>();
        for forbidden in [
            "payload",
            "hash",
            "safe_summary",
            "bytes",
            "body",
            "header",
            "sse",
            "raw_error",
            "context",
        ] {
            assert!(
                property_names.iter().all(|name| !name.contains(forbidden)),
                "{schema_name} documents forbidden property family {forbidden}"
            );
        }
    }
}

#[test]
fn r103_manager_openapi_channel_history_and_all_local_references_are_closed() {
    fn walk(value: &serde_yaml::Value, root: &serde_yaml::Value, count: &mut usize) {
        match value {
            serde_yaml::Value::Mapping(mapping) => {
                if let Some(reference) = mapping
                    .get(serde_yaml::Value::String("$ref".to_string()))
                    .and_then(serde_yaml::Value::as_str)
                {
                    assert!(
                        reference.starts_with("#/"),
                        "unsupported external reference {reference}"
                    );
                    let mut target = root;
                    for part in reference[2..].split('/') {
                        let key = part.replace("~1", "/").replace("~0", "~");
                        target = target
                            .get(key.as_str())
                            .unwrap_or_else(|| panic!("unresolved local reference {reference}"));
                    }
                    assert!(!target.is_null(), "null reference {reference}");
                    *count += 1;
                }
                for child in mapping.values() {
                    walk(child, root, count);
                }
            }
            serde_yaml::Value::Sequence(items) => {
                for child in items {
                    walk(child, root, count);
                }
            }
            _ => {}
        }
    }
    for source in [
        include_str!("../../../../../docs/openapi/manager-provider.openapi.yaml"),
        include_str!("../../../../../docs/openapi/manager-request-record.openapi.yaml"),
        include_str!("../../../../../docs/openapi/manager-logical-model.openapi.yaml"),
        include_str!("../../../../../docs/openapi/manager-cost-analysis.openapi.yaml"),
    ] {
        let document: serde_yaml::Value = serde_yaml::from_str(source).unwrap();
        let labels = document["components"]["schemas"]["ChannelType"]["enum"]
            .as_sequence()
            .unwrap();
        let expected = cyder_domain::channel::ChannelType::ALL
            .into_iter()
            .map(|channel| serde_yaml::Value::String(channel.as_str().to_string()))
            .collect::<Vec<_>>();
        assert_eq!(labels, &expected);
        let mut count = 0;
        walk(&document, &document, &mut count);
        assert!(count > 0);
    }
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-request-record.openapi.yaml"
    ))
    .unwrap();
    let schemas = &document["components"]["schemas"];
    for field in ["generation_api_policy", "generation_selection"] {
        assert!(
            schemas["HistoricalChannelApi"]["required"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|item| item.as_str() == Some(field))
        );
        assert!(schemas["HistoricalChannelApi"]["properties"][field].is_mapping());
    }
    assert_eq!(
        schemas["FrozenChannelApiIdentity"]["properties"]["rules_version"]["enum"],
        serde_yaml::to_value([1, 2]).unwrap()
    );
    assert_eq!(
        schemas["FrozenGenerationApiPolicy"]["properties"]["rules_version"]["const"].as_u64(),
        Some(2)
    );
    for (name, field) in [
        ("ChannelApiSelectedDetail", "generation_selection"),
        (
            "ChannelApiPlanningFailedDetail",
            "generation_planning_failure",
        ),
    ] {
        assert!(schemas[name]["properties"][field].is_mapping());
    }
}
