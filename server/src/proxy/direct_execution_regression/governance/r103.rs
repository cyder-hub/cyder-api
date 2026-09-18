use super::super::generation::r103_channels::{APIS, force_api, native_response};
use super::*;
use crate::service::runtime::{
    ApiKeyGovernanceService, FixedApiKeyGovernanceClock,
    api_key_governance::MemoryApiKeyRuntimeStore,
};
use cyder_database::api_key::{ApiKeyRepository, UpdateApiKeyMetadataPayload};

async fn update_key(router: &RouterFixture, mut update: UpdateApiKeyMetadataPayload) {
    update.expected_revision =
        ApiKeyRepository::get_by_id(&router.app_state.database(), router.downstream_api_key_id)
            .await
            .unwrap()
            .revision;
    router
        .app_state
        .admin()
        .api_key
        .update_api_key(router.downstream_api_key_id, update)
        .await
        .unwrap();
}

#[test]
fn r103_sixteen_concurrency_cells_reject_second_request_while_first_owns_lease() {
    let mut cells = 0;
    for (channel, api, path) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            let case = format!(
                "r103-governance-concurrency-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                let gate = Arc::new(UpstreamReplyGate::default());
                let upstream = TestUpstream::spawn(ScriptedReply::GatedJson {
                    status: StatusCode::OK,
                    body: native_response(channel, api),
                    gate: Arc::clone(&gate),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                force_api(&router, channel, api).await;
                update_key(
                    &router,
                    UpdateApiKeyMetadataPayload {
                        max_concurrent_requests: Some(Some(1)),
                        ..Default::default()
                    },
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
                let admitted = router.send(&fixture, false, &fixture.request.downstream);
                tokio::pin!(admitted);
                tokio::select! {
                    _ = gate.wait_arrived() => {},
                    _ = &mut admitted => panic!("{case}: first request must wait at real upstream"),
                }
                let rejected = router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await;
                assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS, "{case}");
                axum::body::to_bytes(rejected.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let record = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(record.upstream_outcome, UpstreamOutcome::NotDispatched);
                assert_eq!(
                    record.error_code.as_deref(),
                    Some("concurrency_limit_error"),
                    "{case}: rejection must come from the held lease"
                );
                assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case).await;
                assert_eq!(
                    upstream.requests().await.len(),
                    1,
                    "{case}: only the owner dispatches"
                );
                gate.release();
                let response = admitted.await;
                assert_eq!(response.status(), StatusCode::OK, "{case}");
                let delivered = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                super::super::generation::r103_channels::assert_basic_delivery(
                    fixture.protocol,
                    false,
                    &delivered,
                    &case,
                );
                let success = router.wait_for_record(RequestRecordStatus::Success).await;
                assert_initial_cost_evidence(
                    &router.app_state,
                    &success,
                    RatingStatus::Rated,
                    &case,
                )
                .await;
                assert_metered_terminal_settlement_applied(&router, &success, &before).await;
                router.wait_for_api_key_lease_release().await;
                assert_eq!(upstream.requests().await[0].path, path);
                assert_eq!(router.request_records().await.len(), 2);
                upstream.shutdown().await;
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}

#[test]
fn r103_sixty_four_acl_expiry_rate_card_credit_cells_refuse_without_dispatch_or_financial_facts() {
    let mut cells = 0;
    for gate in ["acl", "expiry", "rate_card", "credit"] {
        for (channel, api, _) in APIS {
            for (downstream, mut fixture) in openai_target_fixtures() {
                fixture.channel_type = channel;
                let case = format!(
                    "r103-governance-{gate}-{}-{}-{downstream}",
                    channel.as_str(),
                    api.as_str()
                );
                let runtime_name = case.clone();
                run_case(&runtime_name, move |context| async move {
                    let upstream =
                        TestUpstream::spawn_json(StatusCode::OK, native_response(channel, api))
                            .await;
                    let router = RouterFixture::new_with_default_action(
                        context,
                        &fixture,
                        &upstream.base_url,
                        if gate == "acl" {
                            Action::Deny
                        } else {
                            Action::Allow
                        },
                    )
                    .await;
                    force_api(&router, channel, api).await;
                    match gate {
                        "expiry" => {
                            update_key(
                                &router,
                                UpdateApiKeyMetadataPayload {
                                    expires_at: Some(Some(1)),
                                    ..Default::default()
                                },
                            )
                            .await
                        }
                        "rate_card" => {
                            router
                                .update_model_runtime_fields(
                                    Some(cyder_domain::enums::BillingMode::Metered),
                                    None,
                                    None,
                                )
                                .await
                                .unwrap();
                        }
                        "credit" => {
                            let account = configure_metered_ready_router_with_request_price(
                                &router,
                                "USD",
                                "USD",
                                "CNY",
                                Some(0),
                            )
                            .await;
                            router
                                .app_state
                                .admin()
                                .credit_account
                                .adjust(
                                    account.id,
                                    uuid::Uuid::new_v4(),
                                    CreditAdjustmentOperation::SetTo,
                                    ManagerAmountMicros::try_new(0).unwrap(),
                                    "r103 exhausted credit fixture".into(),
                                )
                                .await
                                .unwrap();
                        }
                        "acl" => {}
                        _ => unreachable!(),
                    }
                    router
                        .app_state
                        .secret_encryption()
                        .reset_decrypt_call_count();
                    let response = router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await;
                    assert_eq!(
                        response.status(),
                        match gate {
                            "acl" | "expiry" => StatusCode::FORBIDDEN,
                            "rate_card" => StatusCode::SERVICE_UNAVAILABLE,
                            "credit" => StatusCode::TOO_MANY_REQUESTS,
                            _ => unreachable!(),
                        },
                        "{case}"
                    );
                    axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .unwrap();
                    assert!(
                        upstream.requests().await.is_empty(),
                        "{case}: no admission failure dispatches"
                    );
                    if gate == "expiry" {
                        router.app_state.flush_request_records().await;
                        assert!(
                            router.request_records().await.is_empty(),
                            "{case}: failed authentication creates no billable record"
                        );
                        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
                        upstream.shutdown().await;
                        return;
                    }
                    let record = if gate == "acl" {
                        router
                            .wait_for_record_without_source(RequestRecordStatus::Error)
                            .await
                    } else {
                        router.wait_for_record(RequestRecordStatus::Error).await
                    };
                    assert_eq!(
                        record.upstream_outcome,
                        UpstreamOutcome::NotDispatched,
                        "{case}"
                    );
                    assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case)
                        .await;
                    assert!(
                        CreditAccountRepository::load_settlement_by_request(
                            &router.app_state.database(),
                            record.internal_record_id()
                        )
                        .await
                        .unwrap()
                        .is_none(),
                        "{case}"
                    );
                    if matches!(gate, "acl" | "expiry") {
                        assert_eq!(
                            router.app_state.secret_encryption().decrypt_call_count(),
                            0,
                            "{case}: credentials stay sealed"
                        );
                    }
                    router.wait_for_api_key_lease_release().await;
                    upstream.shutdown().await;
                });
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 64);
}

#[test]
fn r103_sixty_four_rpm_request_and_token_quota_cells_admit_once_then_refuse_second_dispatch() {
    let mut cells = 0;
    for gate in ["rpm", "request_quota", "daily_tokens", "monthly_tokens"] {
        for (channel, api, path) in APIS {
            for (downstream, mut fixture) in openai_target_fixtures() {
                fixture.channel_type = channel;
                let case = format!(
                    "r103-governance-{gate}-{}-{}-{downstream}",
                    channel.as_str(),
                    api.as_str()
                );
                let runtime_name = case.clone();
                run_case(&runtime_name, move |context| async move {
                    let upstream =
                        TestUpstream::spawn_json(StatusCode::OK, native_response(channel, api))
                            .await;
                    let mut router =
                        RouterFixture::new(context, &fixture, &upstream.base_url).await;
                    force_api(&router, channel, api).await;
                    update_key(
                        &router,
                        UpdateApiKeyMetadataPayload {
                            rate_limit_rpm: (gate == "rpm").then_some(Some(1)),
                            quota_daily_requests: (gate == "request_quota").then_some(Some(1)),
                            quota_daily_tokens: (gate == "daily_tokens").then_some(Some(1)),
                            quota_monthly_tokens: (gate == "monthly_tokens").then_some(Some(1)),
                            ..Default::default()
                        },
                    )
                    .await;
                    let mut state = (*router.app_state).clone();
                    *state.api_key_governance_mut_for_test() =
                        Arc::new(ApiKeyGovernanceService::new_with_clock(
                            Arc::clone(&state.database()),
                            Arc::new(MemoryApiKeyRuntimeStore::default()),
                            Arc::new(FixedApiKeyGovernanceClock::new(1_789_704_000_000)),
                        ));
                    router.app_state = Arc::new(state);
                    let before = configure_metered_ready_router_with_request_price(
                        &router,
                        "USD",
                        "USD",
                        "CNY",
                        Some(0),
                    )
                    .await;
                    let admitted = router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await;
                    assert_eq!(admitted.status(), StatusCode::OK, "{case}");
                    let delivered = axum::body::to_bytes(admitted.into_body(), usize::MAX)
                        .await
                        .unwrap();
                    super::super::generation::r103_channels::assert_basic_delivery(
                        fixture.protocol,
                        false,
                        &delivered,
                        &case,
                    );
                    let success = router.wait_for_record(RequestRecordStatus::Success).await;
                    assert_initial_cost_evidence(
                        &router.app_state,
                        &success,
                        RatingStatus::Rated,
                        &case,
                    )
                    .await;
                    assert_metered_terminal_settlement_applied(&router, &success, &before).await;
                    router.wait_for_api_key_lease_release().await;
                    let rejected = router
                        .send(&fixture, false, &fixture.request.downstream)
                        .await;
                    assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS, "{case}");
                    assert!(rejected.headers().get("retry-after").is_some(), "{case}");
                    axum::body::to_bytes(rejected.into_body(), usize::MAX)
                        .await
                        .unwrap();
                    let record = router.wait_for_record(RequestRecordStatus::Error).await;
                    assert_eq!(record.upstream_outcome, UpstreamOutcome::NotDispatched);
                    assert_eq!(
                        record.error_code.as_deref(),
                        Some(if gate == "rpm" {
                            "rate_limit_error"
                        } else {
                            "quota_exhausted_error"
                        }),
                        "{case}: quota/RPM rejection must not be masked by exhausted credit"
                    );
                    assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case)
                        .await;
                    let requests = upstream.requests().await;
                    assert_eq!(requests.len(), 1, "{case}");
                    assert_eq!(requests[0].path, path);
                    assert_eq!(router.request_records().await.len(), 2);
                    router.wait_for_api_key_lease_release().await;
                    upstream.shutdown().await;
                });
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 64);
}
