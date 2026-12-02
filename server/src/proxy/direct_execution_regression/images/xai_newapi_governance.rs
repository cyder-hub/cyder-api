use super::*;
use cyder_domain::credit::CreditAdjustmentOperation;

#[tokio::test]
async fn governance_direct_logical_suffix_and_acl_preserve_one_target() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream = MockUpstream::spawn(
            json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
        )
        .await;
        let mut fixture = ImageRouterFixture::new(
            &format!("{name}-namespaces.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let physical_name = fixture.requested_model.clone();
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":physical_name,"prompt":"direct"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        fixture
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let expected_dispatches = if channel == ChannelType::Xai {
            let unsupported = fixture
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    fixture.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: fixture.provider_id,
                        request_contract:
                            cyder_domain::channel::ApiRequestContractId::XaiImagesGenerations,
                        model_id: None,
                        suffix: Some("governed".into()),
                        enabled: true,
                        expose_in_models: true,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Header,
                            target: "x-image-suffix".into(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!("applied"))),
                            description: None,
                        }],
                    },
                )
                .await;
            assert!(unsupported.is_err());
            2
        } else {
            fixture.select_generation_suffix("governed").await;
            let (response, request_id) = fixture
                .post_json(
                    "/openai/v1/images/generations",
                    json!({"model":fixture.requested_model,"prompt":"suffix"}),
                )
                .await;
            let (status, body) = consume(response).await;
            assert_eq!(status, StatusCode::OK, "{name}: {body}");
            fixture
                .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
                .await;
            assert_eq!(
                upstream.requests().await[1].headers["x-image-suffix"],
                "applied"
            );
            3
        };
        let logical_id = fixture
            .create_follow_target_logical(&format!("{name}-logical-image"))
            .await;
        fixture.allow_only_logical(logical_id).await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"logical"}),
            )
            .await;
        assert_eq!(consume(response).await.0, StatusCode::OK);
        fixture
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":physical_name,"prompt":"denied"}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        fixture
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", false)
            .await;
        assert_eq!(upstream.requests().await.len(), expected_dispatches);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn xai_chat_suffix_uses_applicable_conversation_contract() {
    let upstream=MockUpstream::spawn(json!({"id":"chat-1","object":"chat.completion","created":1,"model":"upstream-image-model","choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens":2,"total_tokens":5}})).await;
    let mut fixture = ImageRouterFixture::new_for_conversation_api(
        "xai-chat-suffix.sqlite",
        ChannelType::Xai,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    fixture
        .app_state
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id,
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id,
                request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
                model_id: None,
                suffix: Some("chat-suffix".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-chat-suffix".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!("applied"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    fixture.requested_model.push_str("-chat-suffix");
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hello"}]}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    assert_eq!(upstream.requests().await.len(), 1);
    assert_eq!(
        upstream.requests().await[0].headers["x-chat-suffix"],
        "applied"
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn governance_disabled_expired_and_user_rpm_dispatch_zero_when_denied() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream = MockUpstream::spawn(
            json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
        )
        .await;
        let fixture = ImageRouterFixture::new(
            &format!("{name}-key-governance.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        {
            fixture
                .update_key(|draft| {
                    draft.is_enabled = false;
                })
                .await
                .unwrap();
        };
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"disabled"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert!(status.is_client_error(), "{status}: {body}");
        {
            fixture
                .update_key(|draft| {
                    draft.is_enabled = true;
                    draft.expires_at = Some(chrono::Utc::now().timestamp_millis() - 1);
                })
                .await
                .unwrap();
        };
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"expired"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert!(status.is_client_error(), "{status}: {body}");
        {
            fixture
                .update_key(|draft| {
                    draft.expires_at = None;
                })
                .await
                .unwrap();
            fixture
                .update_user_limits(|draft| {
                    draft.rate_limit_rpm = Some(1);
                })
                .await
                .unwrap();
        };
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"first"}),
            )
            .await;
        assert_eq!(consume(response).await.0, StatusCode::OK);
        fixture
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"quota"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert!(status.is_client_error(), "{status}: {body}");
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn governance_zero_credit_and_duplicate_manager_receipt() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "newapi-zero-credit.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let account = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let key = cyder_database::user::UserKeyRepository::get_by_id(
        fixture.database(),
        fixture.downstream_key_id,
    )
    .await
    .unwrap();
    assert_eq!(account.user_id(), key.user_id);
    let operation_id = uuid::Uuid::new_v4().to_string();
    let adjustment = || crate::service::admin::user::AdjustUserWalletRequest {
        operation_id: operation_id.clone(),
        operation: CreditAdjustmentOperation::SetTo,
        amount_micros: 0,
        reason: "test zero balance".into(),
    };
    let first = fixture
        .app_state
        .admin()
        .user
        .adjust_wallet(key.user_id, adjustment())
        .await
        .unwrap();
    assert!(first.created);
    let replay = fixture
        .app_state
        .admin()
        .user
        .adjust_wallet(key.user_id, adjustment())
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(first.operation_id, replay.operation_id);
    assert_eq!(first.wallet.revision, replay.wallet.revision);
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"credit denied"}),
        )
        .await;
    assert!(response.status().is_client_error());
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn governance_rpm_and_stream_concurrency_are_pre_dispatch() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "newapi-rpm.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    {
        fixture
            .update_user_limits(|draft| {
                draft.rate_limit_rpm = Some(1);
            })
            .await
            .unwrap();
    };
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"first"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"rate limited"}),
        )
        .await;
    assert!(response.status().is_client_error());
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;

    let started = Arc::new(tokio::sync::Notify::new());
    let first=Bytes::from_static(b"event: image_generation.partial_image\ndata: {\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}\n\n");
    let upstream =
        MockUpstream::spawn_pending_stream("text/event-stream", first, Arc::clone(&started)).await;
    let fixture = ImageRouterFixture::new(
        "newapi-concurrency.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    {
        fixture
            .update_user_limits(|draft| {
                draft.max_concurrent_requests = Some(1);
            })
            .await
            .unwrap();
    };
    let (first_response, first_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"first","stream":true}),
        )
        .await;
    assert_eq!(first_response.status(), StatusCode::OK);
    let (second_response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"second","stream":true}),
        )
        .await;
    assert!(
        second_response.status().is_client_error(),
        "{}",
        second_response.status()
    );
    assert_eq!(upstream.requests().await.len(), 1);
    drop(first_response);
    fixture
        .assert_native_terminal(&first_id, "IMAGE_GENERATION", "CANCELLED", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn native_additional_user_key_executes_with_group_and_diagnostic_selection() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "native-additional-key-selection.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let owner = fixture
        .app_state
        .admin()
        .user
        .create_user(crate::service::admin::user::CreateUserRequest {
            username: "additional_owner".into(),
            nickname: "Additional Owner".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 1_000_000,
        })
        .await
        .unwrap();
    let issued = fixture
        .app_state
        .admin()
        .user
        .issue_key(
            owner.id,
            crate::service::admin::user::CreateUserKeyRequest {
                name: "Additional Key".into(),
                description: None,
                is_enabled: true,
                expires_at: None,
            },
        )
        .await
        .unwrap();
    let old_key = issued.api_key.as_str();
    let key_hash = cyder_domain::api_key::hash_api_key(old_key);
    let group = fixture
        .app_state
        .user_group_admin()
        .create(
            GroupDraft {
                name: "native-key-execution".into(),
                description: None,
                default_action: GroupAction::Allow,
                is_enabled: true,
                rules: Vec::new(),
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .expect("native fixture creates explicit group access");
    let retained_owner =
        cyder_database::user::UserKeyRepository::get_by_hash(fixture.database(), &key_hash)
            .await
            .unwrap()
            .expect("additional Key has an independent User owner");
    for user_id in [fixture.downstream_user_id(), retained_owner.user_id] {
        let _ = fixture
            .app_state
            .user_model_access()
            .trusted_lease()
            .await
            .unwrap()
            .access_state_id();
        fixture
            .app_state
            .user_group_admin()
            .patch_members(
                user_id,
                cyder_domain::user_group::MembershipDelta {
                    add_group_ids: vec![group.state.id],
                    remove_group_ids: vec![],
                },
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .expect("each owner receives the explicit group grant");
    }
    let (response, request_id) = fixture
        .post_json_with_key(
            old_key,
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"additional key calls configured provider"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    assert_eq!(upstream.requests().await.len(), 1);
    let diagnostics = &fixture.app_state.admin().model_diagnostics;
    let settings = diagnostics.get_settings().await.unwrap();
    assert_eq!(settings.default_api_key_id, None);
    assert_eq!(settings.revision, 0);
    let selected = diagnostics
        .update_settings(
            crate::service::admin::model_diagnostics::UpdateDiagnosticSettingsInput {
                expected_revision: settings.revision,
                default_api_key_id: Some(issued.key.id),
            },
        )
        .await
        .unwrap();
    assert_eq!(selected.default_api_key_id, Some(issued.key.id));
    assert_eq!(selected.revision, 1);
    assert_eq!(
        selected.availability,
        crate::service::admin::model_diagnostics::DiagnosticApiKeyAvailability::Available
    );
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_shutdown_fence_rejects_before_upstream_dispatch() {
    use crate::service::lifecycle::ShutdownCause;
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "newapi-shutdown-fence.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .app_state
        .proxy_lifecycle()
        .begin_shutdown(ShutdownCause::ExternalSignal);
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"after fence"}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(upstream.requests().await.is_empty());
    upstream.stop().await;
    fixture.close().await;
}
