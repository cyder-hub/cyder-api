use super::*;
use cyder_database::credit_account::CreditAccountRepository;
use cyder_database::fx_rate::{FxManualObservationInput, FxRateRepository};
use cyder_database::request_artifact::RequestArtifactV4Repository;
use cyder_database::statistics::StatisticsRepository;
use cyder_domain::cost::rate_card::CurrencyCode;
use cyder_domain::cost::rate_card::v2::{
    ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2, SpecLabelV2,
};
use cyder_domain::fx::{FxRatePair, FxRatio};

#[tokio::test]
async fn r105_r109_platform_money_never_changes_flat_image_rating_or_credit() {
    for (channel, channel_name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        for (ordinal, platform_amount) in [1_i64, 999_999_999_i64].into_iter().enumerate() {
            let upstream=MockUpstream::spawn(json!({
                "created":1,"data":[{"url":"https://images.example.invalid/final.png"}],
                "cost_in_usd_ticks":platform_amount,"cost_in_nano_usd":platform_amount,"cost":platform_amount,
                "usage":{"cost":platform_amount}
            })).await;
            let fixture = ImageRouterFixture::new(
                &format!("r10509-{channel_name}-money-{ordinal}.sqlite"),
                channel,
                &upstream.base_url,
                image_capabilities(),
            )
            .await;
            fixture
                .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
                .await;
            let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
                .await
                .unwrap()
                .unwrap();
            let (response, request_id) = fixture
                .post_json(
                    "/openai/v1/images/generations",
                    json!({"model":fixture.requested_model,"prompt":"draw","n":1}),
                )
                .await;
            let (status, body) = consume(response).await;
            assert_eq!(status, StatusCode::OK, "{channel_name}: {body}");
            assert_eq!(body["cost"], platform_amount);
            fixture
                .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
                .await;
            let record = QueryV2Repository::get_request(fixture.database(), request_id)
                .await
                .unwrap();
            let artifact_context = RequestArtifactV4Repository::get_record_context(
                fixture.database(),
                &record.request_id,
            )
            .await
            .unwrap();
            assert_eq!(artifact_context.artifacts.len(), 4);
            assert_eq!(
                record.settlement_status.as_deref(),
                Some("SETTLED"),
                "{record:?}"
            );
            assert_eq!(record.cost.known_source_amount_picos, Some(7));
            assert_eq!(record.known_input_tokens, None);
            assert_eq!(record.known_output_tokens, None);
            let costs =
                QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
                    .await
                    .unwrap();
            assert_eq!(costs.len(), 1);
            assert_eq!(costs[0].source_amount_picos, Some(7));
            let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                after.projection.available_amount_picos,
                before.projection.available_amount_picos - 7
            );
            assert_eq!(
                after.projection.consumed_amount_picos,
                before.projection.consumed_amount_picos + 7
            );
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn r105_r109_host_and_tool_keep_separate_rated_components() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream=MockUpstream::spawn(json!({
            "id":"resp-1","object":"response","created_at":1,"status":"completed","model":"upstream-image-model",
            "output":[{"id":"ig-1","type":"image_generation_call","status":"completed","result":PNG}],
            "usage":{"input_tokens":1,"input_tokens_details":{"cached_tokens":0},"output_tokens":2,"total_tokens":3},
            "cost_in_usd_ticks":123_456_789,"cost":999_999
        })).await;
        let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
            &format!("r10509-{name}-tool-billing.sqlite"),
            channel,
            ChannelApiId::Responses,
            &upstream.base_url,
            ModelCapabilitySet::from_array([
                ModelCapability::Conversation,
                ModelCapability::ConversationImageOutput,
            ]),
        )
        .await;
        let tool_id = fixture
            .create_and_select_hosted_image_tool("billed-image-tool")
            .await;
        fixture
            .make_model_scenes_metered(
                fixture.physical_model_id,
                &[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 5)],
            )
            .await;
        fixture
            .make_model_scenes_metered(
                tool_id,
                &[(BillingScene::HostedImageTool, IMAGE_OUTPUT_FINAL, 2)],
            )
            .await;
        for (model_id, scene, mode) in [
            (
                fixture.physical_model_id,
                BillingScene::Conversation,
                AccountingMode::WalletOnly,
            ),
            (
                tool_id,
                BillingScene::HostedImageTool,
                AccountingMode::CostOnly,
            ),
        ] {
            let detail = fixture
                .app_state
                .admin()
                .model
                .get_model_detail(model_id)
                .await
                .unwrap();
            let profile = detail
                .model
                .billing_profiles
                .iter()
                .find(|profile| profile.scene == scene)
                .unwrap();
            fixture
                .app_state
                .admin()
                .model
                .update_billing_profile(
                    model_id,
                    scene,
                    UpdateBillingProfileInput {
                        expected_revision: profile.revision,
                        draft: ModelAccountingProfileDraft {
                            accounting_mode: mode,
                            rate_card_id: profile.rate_card_id,
                        },
                    },
                )
                .await
                .unwrap();
        }
        let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
        let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        let (response,request_id)=fixture.post_json("/openai/v1/responses",json!({"model":fixture.requested_model,"input":"draw","tools":[{"type":"image_generation"}]})).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        fixture
            .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = QueryV2Repository::get_request(fixture.database(), request_id)
            .await
            .unwrap();
        assert_eq!(
            record.settlement_status.as_deref(),
            Some("SETTLED"),
            "{record:?}"
        );
        assert_eq!(record.cost.known_source_amount_picos, Some(7));
        let mut costs =
            QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
                .await
                .unwrap();
        costs.sort_by_key(|component| component.component_ordinal);
        assert_eq!(costs.len(), 2);
        assert_eq!(costs[0].model_id, fixture.physical_model_id);
        assert_eq!(costs[0].source_amount_picos, Some(5));
        assert!(costs[0].wallet_debit_enabled);
        assert_eq!(
            costs[0].cost_attribution,
            cyder_domain::cost::accounting::CostAttribution::Excluded
        );
        assert_eq!(costs[1].model_id, tool_id);
        assert_eq!(costs[1].source_amount_picos, Some(2));
        assert!(!costs[1].wallet_debit_enabled);
        assert_eq!(
            costs[1].cost_attribution,
            cyder_domain::cost::accounting::CostAttribution::Included
        );
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.projection.available_amount_picos,
            before.projection.available_amount_picos - 5
        );
        assert_eq!(
            after.projection.consumed_amount_picos,
            before.projection.consumed_amount_picos + 5
        );
        assert_eq!(upstream.requests().await.len(), 1);
        let pending = StatisticsRepository::pending_items(fixture.database(), 5_000)
            .await
            .unwrap();
        if !pending.is_empty() {
            let result = fixture.app_state.metrics().tick_statistics_worker().await;
            assert_eq!(result.failed, 0);
        }
        let end_ms = chrono::Utc::now().timestamp_millis();
        let tokens = fixture
            .app_state
            .admin()
            .auth
            .bootstrap("mixed component statistics password")
            .await
            .unwrap();
        let access = &tokens.access_token;
        let valuation = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({}),
        )
        .await;
        assert_eq!(valuation["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&valuation)["known_usd_picos"],
            "7"
        );
        let components = super::accounting::manager_component_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({}),
        )
        .await;
        assert_eq!(components["current"]["totals"]["component_count"], 2);
        assert_eq!(
            super::accounting::statistics_money(&components)["known_usd_picos"],
            "7"
        );
        assert_eq!(components["models"]["items"].as_array().unwrap().len(), 2);
        assert!(
            components["models"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["current"]["requests"]["total"] == 1)
        );
        let user = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({"user_id":fixture.downstream_user_id}),
        )
        .await;
        assert_eq!(user["current"]["totals"]["requests"]["total"], 1);
        let provider = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({"provider_id":fixture.provider_id}),
        )
        .await;
        assert_eq!(provider["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&provider)["known_usd_picos"],
            "7"
        );
        let cost =
            super::accounting::manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({}))
                .await;
        assert_eq!(cost["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&cost)["known_usd_picos"],
            "2"
        );
        let tool = super::accounting::manager_component_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({"model_id":tool_id}),
        )
        .await;
        assert_eq!(tool["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&tool)["known_usd_picos"],
            "2"
        );
        let wallet = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "WALLET_DEBIT",
            json!({}),
        )
        .await;
        assert_eq!(wallet["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&wallet)["known_usd_picos"],
            "5"
        );
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_declared_image_tier_cannot_become_reported_terminal_price() {
    for (channel, name, dimensions, spec, request_extension) in [
        (
            ChannelType::Xai,
            "xai",
            ImageSpecDimensionsV2 {
                pixel_size: false,
                resolution_tier: true,
                quality: false,
            },
            ImageSpecKeyV2 {
                width: None,
                height: None,
                resolution_tier: Some(SpecLabelV2::new("xai.images", "2k").unwrap()),
                quality: None,
            },
            json!({"resolution":"2k"}),
        ),
        (
            ChannelType::NewApi,
            "newapi",
            ImageSpecDimensionsV2 {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            ImageSpecKeyV2 {
                width: Some(1024),
                height: Some(1024),
                resolution_tier: None,
                quality: None,
            },
            json!({"size":"1024x1024"}),
        ),
    ] {
        let upstream = MockUpstream::spawn(
            json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}),
        )
        .await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-{name}-unknown-spec.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 1_000;
        let card = fixture
            .app_state
            .admin()
            .rate_card
            .create(CreateRateCardInput {
                name: format!("{name} requested-only image spec"),
                description: None,
                scene: BillingScene::ImageGeneration,
                currency_code: "USD".into(),
                effective_from,
                pricing: PricingPayloadV2 {
                    standard: Some(PriceProfileV2 {
                        tier_basis: None,
                        base: PriceBandV2 {
                            min_basis_quantity: 0,
                            items: vec![PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPriceV2::SpecTable {
                                    pricing_quantity: 1,
                                    dimensions,
                                    rows: vec![ImageSpecPriceRowV2 {
                                        spec,
                                        amount_picos: 9,
                                    }],
                                    unmatched_spec_default_price: None,
                                },
                                charge_trigger: None,
                            }],
                        },
                        tiers: Vec::new(),
                    }),
                    scheduled: None,
                },
            })
            .await
            .unwrap();
        fixture
            .app_state
            .admin()
            .model
            .update_billing_profile(
                fixture.physical_model_id,
                BillingScene::ImageGeneration,
                UpdateBillingProfileInput {
                    expected_revision: 0,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: AccountingMode::WalletAndCost,
                        rate_card_id: Some(card.id),
                    },
                },
            )
            .await
            .unwrap();
        let wait_ms = effective_from
            .saturating_sub(chrono::Utc::now().timestamp_millis())
            .saturating_add(5);
        tokio::time::sleep(Duration::from_millis(
            u64::try_from(wait_ms).unwrap_or_default(),
        ))
        .await;
        fixture.app_state.catalog().clear_cache().await;
        fixture.app_state.catalog().reload().await;
        let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        let mut request = json!({"model":fixture.requested_model,"prompt":"draw","n":1});
        request
            .as_object_mut()
            .unwrap()
            .extend(request_extension.as_object().unwrap().clone());
        let (response, request_id) = fixture
            .post_json("/openai/v1/images/generations", request)
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        fixture
            .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let record = QueryV2Repository::get_request(fixture.database(), request_id)
            .await
            .unwrap();
        let issues = QueryV2Repository::load_cost_issues(fixture.database(), record.record_id)
            .await
            .unwrap();
        assert!(
            issues.iter().any(|issue| issue.code == "UNKNOWN_SPEC"),
            "{name}: {issues:?}"
        );
        assert_ne!(record.cost.known_source_amount_picos, Some(9));
        let results = QueryV2Repository::load_image_results(fixture.database(), record.record_id)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        if channel == ChannelType::Xai {
            assert!(results[0].width.is_none() && results[0].height.is_none());
            assert_eq!(
                results[0].resolution_namespace.as_deref(),
                Some("xai.images")
            );
            assert_eq!(
                results[0].resolution_source.as_deref(),
                Some("REQUEST_DECLARED")
            );
        } else {
            assert_eq!(
                (results[0].width, results[0].height),
                (Some(1024), Some(1024))
            );
            assert_eq!(results[0].width_source.as_deref(), Some("REQUEST_DECLARED"));
            assert_eq!(
                results[0].height_source.as_deref(),
                Some("REQUEST_DECLARED")
            );
        }
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.projection.consumed_amount_picos,
            before.projection.consumed_amount_picos
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_newapi_stream_prices_only_deduplicated_final_images() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    let terminal = format!(
        "event: image_generation.completed\ndata: {{\"type\":\"image_generation.completed\",\"id\":\"same\",\"data\":[{{\"b64_json\":\"{PNG}\"}},{{\"url\":\"https://images.example.invalid/two.png\"}}]}}\n\n"
    );
    let sse = format!(
        "event: image_generation.partial_image\ndata: {{\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}}\n\n{terminal}{terminal}data: [DONE]\n\n"
    );
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(sse)).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-stream-billing.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
        .await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw","stream":true,"n":3}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("image_generation.completed"));
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = QueryV2Repository::get_request(fixture.database(), request_id)
        .await
        .unwrap();
    assert_eq!(
        record.settlement_status.as_deref(),
        Some("SETTLED"),
        "{record:?}"
    );
    assert_eq!(record.cost.known_source_amount_picos, Some(14));
    let images = QueryV2Repository::load_image_results(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class == "FINAL")
            .count(),
        2
    );
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 14
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_image_rating_uses_frozen_fx_for_credit() {
    let upstream=MockUpstream::spawn(json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}],"cost":999_999})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-fx-billing.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let at = chrono::Utc::now().timestamp_millis().max(1) - 1_000;
    let pair = FxRatePair::try_new(
        CurrencyCode::parse("CNY").unwrap(),
        CurrencyCode::parse("USD").unwrap(),
    )
    .unwrap();
    let fx = FxManualObservationInput::try_new(
        uuid::Uuid::new_v4(),
        pair,
        FxRatio::try_new(2, 1).unwrap(),
        "test rate",
        at,
        chrono::Utc::now().date_naive(),
    )
    .unwrap();
    FxRateRepository::append_manual(fixture.database(), fx)
        .await
        .unwrap();
    let effective_from = chrono::Utc::now().timestamp_millis().max(0) + 1_000;
    let card = fixture
        .app_state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "New API CNY image rate".into(),
            description: None,
            scene: BillingScene::ImageGeneration,
            currency_code: "CNY".into(),
            effective_from,
            pricing: PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![PriceItemV2 {
                            selector: PriceSelectorV2::Usage {
                                key: IMAGE_OUTPUT_FINAL,
                            },
                            unit_price: UnitPriceV2::Flat {
                                amount_picos: 7,
                                pricing_quantity: 1,
                            },
                            charge_trigger: None,
                        }],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        })
        .await
        .unwrap();
    fixture
        .app_state
        .admin()
        .model
        .update_billing_profile(
            fixture.physical_model_id,
            BillingScene::ImageGeneration,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(card.id),
                },
            },
        )
        .await
        .unwrap();
    let wait_ms = effective_from
        .saturating_sub(chrono::Utc::now().timestamp_millis())
        .saturating_add(5);
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(wait_ms).unwrap_or_default(),
    ))
    .await;
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = QueryV2Repository::get_request(fixture.database(), request_id)
        .await
        .unwrap();
    assert_eq!(
        record.settlement_status.as_deref(),
        Some("SETTLED"),
        "{record:?}"
    );
    assert_eq!(record.cost.known_source_amount_picos, Some(7));
    assert_eq!(record.cost.usd_amount_picos, Some(14));
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 14
    );
    let replacement = FxManualObservationInput::try_new(
        uuid::Uuid::new_v4(),
        FxRatePair::try_new(
            CurrencyCode::parse("CNY").unwrap(),
            CurrencyCode::parse("USD").unwrap(),
        )
        .unwrap(),
        FxRatio::try_new(3, 1).unwrap(),
        "later operator rate",
        chrono::Utc::now().timestamp_millis(),
        chrono::Utc::now().date_naive(),
    )
    .unwrap();
    FxRateRepository::append_manual(fixture.database(), replacement)
        .await
        .unwrap();
    let historical = QueryV2Repository::get_request(fixture.database(), record.request_id)
        .await
        .unwrap();
    assert_eq!(historical.cost.usd_amount_picos, Some(14));
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_post_dispatch_bad_image_is_unknown_exposure_not_free() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream =
            MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"QUE="}],"cost":0})).await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-{name}-bad-image-billing.sqlite"),
            channel,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        fixture
            .make_scenes_metered(&[(BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 7)])
            .await;
        let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"draw"}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        fixture
            .assert_v20(&request_id, "IMAGE_GENERATION", "ERROR", true)
            .await;
        let record = QueryV2Repository::get_request(fixture.database(), request_id)
            .await
            .unwrap();
        assert!(
            QueryV2Repository::load_image_results(fixture.database(), record.record_id)
                .await
                .unwrap()
                .is_empty()
        );
        let issues = QueryV2Repository::load_cost_issues(fixture.database(), record.record_id)
            .await
            .unwrap();
        assert!(
            issues.iter().any(|issue| issue.code == "MISSING_USAGE"),
            "{name}: {issues:?}"
        );
        assert_ne!(record.cost.known_source_amount_picos, Some(7));
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.projection.available_amount_picos,
            before.projection.available_amount_picos
        );
        assert_eq!(
            after.projection.unknown_exposure_count,
            before.projection.unknown_exposure_count + 1
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}
