use super::r103_channels::{force_api, native_response};
use super::*;
use cyder_domain::channel::ChannelApiId;

#[test]
fn r103_clinepass_four_downstream_platform_and_malformed_envelopes_preserve_actual_financial_artifacts()
 {
    let mut cells = 0;
    for kind in [
        "platform_false",
        "missing_success",
        "non_object_data",
        "inner_error",
    ] {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = ChannelType::Clinepass;
            let case = format!("r103-cline-envelope-{kind}-{downstream}");
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                let mut envelope =
                    native_response(ChannelType::Clinepass, ChannelApiId::ChatCompletions);
                match kind {
                    "platform_false" => envelope["success"] = json!(false),
                    "missing_success" => {
                        envelope.as_object_mut().unwrap().remove("success");
                    }
                    "non_object_data" => envelope["data"] = json!([]),
                    "inner_error" => {
                        envelope["data"]["error"] =
                            json!({"message":"r103 inner application error"})
                    }
                    _ => unreachable!(),
                }
                let raw = serde_json::to_vec(&envelope).unwrap();
                let upstream = TestUpstream::spawn_json(StatusCode::OK, envelope).await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                force_api(
                    &router,
                    ChannelType::Clinepass,
                    ChannelApiId::ChatCompletions,
                )
                .await;
                let before = configure_metered_ready_router_with_request_price(
                    &router,
                    "USD",
                    "USD",
                    "CNY",
                    Some(0),
                )
                .await;
                let response = router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await;
                assert!(
                    !response.status().is_success(),
                    "{case}: HTTP 200 upstream cannot bypass platform/content validation"
                );
                let request_id = assert_downstream_request_identity(&response);
                let downstream_bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&downstream_bytes).unwrap();
                assert!(
                    body.get("choices").is_none(),
                    "{case}: no successful completion escapes"
                );
                let record = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(record.upstream_http_status, Some(200));
                let reported = matches!(kind, "platform_false" | "inner_error");
                assert_eq!(
                    record.upstream_outcome,
                    if reported {
                        UpstreamOutcome::Failed
                    } else {
                        UpstreamOutcome::Indeterminate
                    },
                    "{case}"
                );
                let frozen = record
                    .target
                    .as_ref()
                    .unwrap()
                    .channel_api
                    .as_ref()
                    .unwrap();
                assert_eq!(frozen.identity.api().channel_type, ChannelType::Clinepass);
                assert_eq!(frozen.identity.api().api_id, ChannelApiId::ChatCompletions);
                let usage =
                    cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                        &router.app_state.database(),
                        record.internal_record_id(),
                    )
                    .await
                    .unwrap()
                    .unwrap();
                usage
                    .validate_for_profile(UsageProducerProfile::ClinepassChatGeneration)
                    .unwrap();
                assert_eq!(
                    usage.meters().get(UsageMeter::RequestCount).quantity(),
                    Some(1)
                );
                if reported {
                    assert_eq!(
                        usage
                            .meters()
                            .get(UsageMeter::TokenUncachedInput)
                            .quantity(),
                        Some(5),
                        "{case}: legal independent usage survives content/platform failure"
                    );
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenOutput).quantity(),
                        Some(7),
                        "{case}"
                    );
                } else {
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenUncachedInput),
                        UsageValue::Unavailable,
                        "{case}: malformed envelope cannot become trusted zero"
                    );
                    assert_eq!(
                        usage.meters().get(UsageMeter::TokenOutput),
                        UsageValue::Unavailable,
                        "{case}"
                    );
                }
                let cost = CostFactRepository::load(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .unwrap()
                .unwrap();
                let status = if reported {
                    RatingStatus::Rated
                } else {
                    RatingStatus::PartiallyRated
                };
                assert_eq!(
                    cost.fact.status(),
                    status,
                    "{case}: {:?}",
                    cost.fact.issues()
                );
                assert_initial_cost_evidence(&router.app_state, &record, status, &case).await;
                assert_eq!(
                    cost.fact
                        .calculated()
                        .or_else(|| cost.fact.known_subtotal())
                        .unwrap()
                        .amount_picos,
                    if reported { 12_000_000_000_000 } else { 0 },
                    "{case}"
                );
                assert_eq!(
                    cost.fact.calculated().is_some(),
                    reported,
                    "{case}: full cost requires trusted meters"
                );
                assert_metered_terminal_settlement_applied(&router, &record, &before).await;
                let settlement = CreditAccountRepository::load_settlement_by_request(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .unwrap()
                .unwrap();
                assert_eq!(
                    settlement.status == cyder_domain::enums::CreditSettlementStatus::Settled,
                    reported
                );
                assert_eq!(
                    settlement.converted_amount_picos,
                    Some(if reported { 84_000_000_000_000 } else { 0 }),
                    "{case}"
                );
                let requests = upstream.requests().await;
                assert_eq!(
                    requests.len(),
                    1,
                    "{case}: dispatched platform failure never retries"
                );
                assert_eq!(requests[0].path, "/api/v1/chat/completions");
                wait_for_artifact_success(&router.app_state, 4).await;
                for (kind, expected) in [
                    (
                        ArtifactKindV4::DownstreamRequest,
                        serde_json::to_vec(&render_value(
                            &fixture.request.downstream,
                            &router.requested_model(),
                        ))
                        .unwrap(),
                    ),
                    (ArtifactKindV4::UpstreamRequest, requests[0].body.to_vec()),
                    (ArtifactKindV4::UpstreamResponse, raw),
                    (
                        ArtifactKindV4::DownstreamResponse,
                        downstream_bytes.to_vec(),
                    ),
                ] {
                    assert_eq!(
                        read_artifact_identity(&router.app_state, &request_id, kind)
                            .await
                            .as_ref(),
                        expected.as_slice(),
                        "{case}: {kind:?} preserves actual bytes"
                    );
                }
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
                router.wait_for_api_key_lease_release().await;
                assert_eq!(router.request_records().await.len(), 1);
                upstream.shutdown().await;
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}
