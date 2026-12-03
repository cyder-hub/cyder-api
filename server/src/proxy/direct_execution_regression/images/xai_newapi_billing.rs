use super::*;

use cyder_database::fx_rate::FxRateRepository;
use cyder_database::request_artifact::RequestArtifactRepository;
use cyder_domain::cost::rate_card::{
    ImageSpecDimensions, ImageSpecKey, ImageSpecPriceRow, SpecLabel,
};
use cyder_domain::fx::FxFactCandidate;
use cyder_domain::fx::FxRatio;

#[tokio::test]
async fn platform_money_never_changes_flat_image_rating_or_credit() {
    for (channel, channel_name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        for (ordinal, platform_amount) in [1_i64, 999_999_999_i64].into_iter().enumerate() {
            let upstream=MockUpstream::spawn(json!({
                "created":1,"data":[{"url":"https://images.example.invalid/final.png"}],
                "cost_in_usd_ticks":platform_amount,"cost_in_nano_usd":platform_amount,"cost":platform_amount,
                "usage":{"cost":platform_amount}
            })).await;
            let fixture = ImageRouterFixture::new(
                &format!("{channel_name}-money-{ordinal}.sqlite"),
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
                .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
                .await;
            let record = cyder_database::query::RequestQueryRepository::get_detail(
                fixture.database(),
                request_id,
            )
            .await
            .unwrap();
            let artifact_context = RequestArtifactRepository::get_record_context(
                fixture.database(),
                &record.summary.record.request_id,
            )
            .await
            .unwrap();
            assert_eq!(artifact_context.artifacts.len(), 4);
            assert_eq!(
                Some(
                    record
                        .summary
                        .data
                        .primary_wallet_settlement_status
                        .as_str()
                ),
                Some("SETTLED"),
                "{record:?}"
            );
            assert_eq!(record.summary.data.primary_usd_amount_picos, 7);
            assert_eq!(record.summary.totals.usage.known_input_tokens, None);
            assert_eq!(record.summary.totals.usage.known_output_tokens, None);
            assert!(record.tools.is_empty());
            assert_eq!(record.summary.data.primary_amount_picos, 7);
            let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                after.amounts().available(),
                before.amounts().available() - 7
            );
            assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 7);
            assert_eq!(upstream.requests().await.len(), 1);
            upstream.stop().await;
            fixture.close().await;
        }
    }
}

#[tokio::test]
async fn host_and_tool_keep_separate_rated_components() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream=MockUpstream::spawn(json!({
            "id":"resp-1","object":"response","created_at":1,"status":"completed","model":"upstream-image-model",
            "output":[{"id":"ig-1","type":"image_generation_call","status":"completed","result":PNG}],
            "usage":{"input_tokens":1,"input_tokens_details":{"cached_tokens":0},"output_tokens":2,"total_tokens":3},
            "cost_in_usd_ticks":123_456_789,"cost":999_999
        })).await;
        let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
            &format!("{name}-tool-billing.sqlite"),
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
                "USD",
                &[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 5)],
            )
            .await;
        fixture
            .make_model_scenes_metered(
                tool_id,
                "USD",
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
            .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = cyder_database::query::RequestQueryRepository::get_detail(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        assert_eq!(
            Some(
                record
                    .summary
                    .data
                    .primary_wallet_settlement_status
                    .as_str()
            ),
            Some("SETTLED"),
            "{record:?}"
        );
        assert_eq!(
            record
                .summary
                .totals
                .money
                .pricing
                .iter()
                .map(|amount| amount.amount_picos.parse::<i64>().unwrap())
                .sum::<i64>(),
            7
        );
        assert_eq!(
            record.summary.record.model_id,
            Some(fixture.physical_model_id)
        );
        assert_eq!(
            record.tools.first().and_then(|t| t.summary.model_id),
            Some(tool_id)
        );
        assert_eq!(record.summary.data.primary_amount_picos, 5);
        assert_eq!(record.tools[0].summary.amount_picos, 2);
        let primary = record.history.primary.as_ref().unwrap();
        assert!(primary.accounting_mode.requires_wallet());
        assert!(!primary.accounting_mode.includes_cost());
        let tool = record
            .history
            .tools
            .first()
            .and_then(|t| t.owner.as_ref())
            .unwrap();
        assert!(!tool.accounting_mode.requires_wallet());
        assert!(tool.accounting_mode.includes_cost());
        assert_eq!(
            record
                .summary
                .totals
                .money
                .cost
                .first()
                .map(|m| m.amount_picos.parse::<i64>().unwrap()),
            Some(2)
        );
        assert_eq!(record.summary.totals.wallet_amount_picos.get(), 5);
        assert_eq!(record.tools[0].summary.wallet_amount_picos, 0);
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.amounts().available(),
            before.amounts().available() - 5
        );
        assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 5);
        assert_eq!(upstream.requests().await.len(), 1);
        let end_ms = chrono::Utc::now().timestamp_millis();
        let tokens = fixture
            .app_state
            .auth()
            .bootstrap_admin("mixed component statistics password")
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
        assert_eq!(valuation["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&valuation), "7");
        let components = super::accounting::manager_component_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({}),
        )
        .await;
        assert_eq!(components["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&components), "7");
        assert_eq!(components["models"]["items"].as_array().unwrap().len(), 2);
        assert!(
            components["models"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["current"]["requests"]["total"]
                    == if row["group"]["id"] == tool_id.to_string() {
                        "0"
                    } else {
                        "1"
                    })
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
        assert_eq!(user["current"]["summary"]["requests"]["total"], "1");
        let provider = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({"provider_id":fixture.provider_id}),
        )
        .await;
        assert_eq!(provider["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&provider), "7");
        let cost =
            super::accounting::manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({}))
                .await;
        assert_eq!(cost["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&cost), "2");
        let tool = super::accounting::manager_component_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "VALUATION",
            json!({"physical_model_id":tool_id}),
        )
        .await;
        assert_eq!(tool["current"]["summary"]["requests"]["total"], "0");
        assert_eq!(super::accounting::statistics_usd(&tool), "2");
        let wallet = super::accounting::manager_usage(
            &fixture,
            access,
            start_ms,
            end_ms,
            "WALLET_DEBIT",
            json!({}),
        )
        .await;
        assert_eq!(wallet["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&wallet), "5");
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn declared_image_tier_cannot_become_reported_terminal_price() {
    for (channel, name, dimensions, spec, request_extension) in [
        (
            ChannelType::Xai,
            "xai",
            ImageSpecDimensions {
                pixel_size: false,
                resolution_tier: true,
                quality: false,
            },
            ImageSpecKey {
                width: None,
                height: None,
                resolution_tier: Some(SpecLabel::new("xai.images", "2k").unwrap()),
                quality: None,
            },
            json!({"resolution":"2k"}),
        ),
        (
            ChannelType::NewApi,
            "newapi",
            ImageSpecDimensions {
                pixel_size: true,
                resolution_tier: false,
                quality: false,
            },
            ImageSpecKey {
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
            &format!("{name}-unknown-spec.sqlite"),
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
                schedule_id: None,
                pricing: PricingPayload {
                    standard: Some(PriceProfile {
                        tier_mode: TierMode::None,
                        base: PriceBand {
                            min_basis_quantity: 0,
                            items: vec![PriceItem {
                                selector: PriceSelector::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price: UnitPrice::SpecTable {
                                    dimensions,
                                    rows: vec![ImageSpecPriceRow {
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
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let record = cyder_database::query::RequestQueryRepository::get_detail(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        let issues = record
            .billing
            .issues
            .iter()
            .chain(record.billing.usage.iter().flat_map(|q| q.issues.iter()))
            .chain(
                record
                    .billing
                    .images
                    .iter()
                    .flat_map(|image| image.issues.iter()),
            )
            .collect::<Vec<_>>();
        assert!(
            issues.iter().any(|issue| issue.code
                == cyder_domain::request_evidence::facts::PricingIssueCode::UnknownSpec),
            "{name}: {issues:?}"
        );
        assert_ne!(record.summary.data.primary_amount_picos, 9);
        let results = record.billing.images.clone();
        assert_eq!(results.len(), 1);
        let spec = results[0].spec.as_ref().unwrap();
        if channel == ChannelType::Xai {
            assert!(spec.dimensions.is_none());
            assert_eq!(record.summary.display.channel_type.as_deref(), Some("XAI"));
            assert_eq!(
                spec.resolution.as_ref().unwrap().source,
                cyder_domain::usage::observation::ImageSpecSource::RequestDeclared
            );
        } else {
            let dimensions = spec.dimensions.as_ref().unwrap();
            assert_eq!((dimensions.width, dimensions.height), (1024, 1024));
            assert_eq!(
                dimensions.source,
                cyder_domain::usage::observation::ImageSpecSource::RequestDeclared
            );
        }
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.amounts().consumed(), before.amounts().consumed());
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn newapi_stream_prices_only_deduplicated_final_images() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";
    let terminal = format!(
        "event: image_generation.completed\ndata: {{\"type\":\"image_generation.completed\",\"id\":\"same\",\"data\":[{{\"b64_json\":\"{PNG}\"}},{{\"url\":\"https://images.example.invalid/two.png\"}}]}}\n\n"
    );
    let sse = format!(
        "event: image_generation.partial_image\ndata: {{\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}}\n\n{terminal}{terminal}data: [DONE]\n\n"
    );
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(sse)).await;
    let fixture = ImageRouterFixture::new(
        "newapi-stream-billing.sqlite",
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
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record =
        cyder_database::query::RequestQueryRepository::get_detail(fixture.database(), request_id)
            .await
            .unwrap();
    assert_eq!(
        Some(
            record
                .summary
                .data
                .primary_wallet_settlement_status
                .as_str()
        ),
        Some("SETTLED"),
        "{record:?}"
    );
    assert_eq!(record.summary.data.primary_amount_picos, 14);
    let images = record.billing.images.clone();
    assert_eq!(
        images
            .iter()
            .filter(|image| image.result_class
                == cyder_domain::usage::observation::ImageResultClass::Final)
            .count(),
        2
    );
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 14
    );
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn newapi_image_rating_uses_frozen_fx_for_credit() {
    let upstream=MockUpstream::spawn(json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}],"cost":999_999})).await;
    let fixture = ImageRouterFixture::new(
        "newapi-fx-billing.sqlite",
        ChannelType::NewApi,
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
            name: "New API CNY image rate".into(),
            description: None,
            scene: BillingScene::ImageGeneration,
            currency_code: "CNY".into(),
            effective_from,
            schedule_id: None,
            pricing: PricingPayload {
                standard: Some(PriceProfile {
                    tier_mode: TierMode::None,
                    base: PriceBand {
                        min_basis_quantity: 0,
                        items: vec![PriceItem {
                            selector: PriceSelector::Usage {
                                key: IMAGE_OUTPUT_FINAL,
                            },
                            unit_price: UnitPrice::Flat { amount_picos: 7 },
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
    let (response, preset_request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw with initial FX"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_native_terminal(&preset_request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let initial = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        preset_request_id,
    )
    .await
    .unwrap();
    assert_eq!(initial.summary.data.primary_amount_picos, 7);
    assert_eq!(initial.summary.data.primary_usd_amount_picos, 1);
    assert_eq!(initial.summary.totals.wallet_amount_picos.get(), 1);
    assert_eq!(initial.fx_facts.len(), 1);
    let fx = &initial.fx_facts[0];
    assert_eq!(
        (
            fx.source,
            fx.rate_numerator.as_str(),
            fx.rate_denominator.as_str()
        ),
        ("PRESET", "72691", "10907")
    );
    let control = FxRateRepository::control(fixture.database()).await.unwrap();
    fixture
        .app_state
        .admin()
        .fx_rate
        .record_manual(crate::service::admin::fx_rate::RecordManualFxRateCommand {
            expected_revision: control.pair().revision(),
            expected_fact_id: control.pair().current_fact_id(),
            rate_picos: 500_000_000_000,
            reason: Some("test rate".into()),
        })
        .await
        .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw"}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_native_terminal(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record =
        cyder_database::query::RequestQueryRepository::get_detail(fixture.database(), request_id)
            .await
            .unwrap();
    assert_eq!(
        Some(
            record
                .summary
                .data
                .primary_wallet_settlement_status
                .as_str()
        ),
        Some("SETTLED"),
        "{record:?}"
    );
    assert_eq!(record.summary.data.primary_amount_picos, 7);
    assert_eq!(record.summary.data.primary_usd_amount_picos, 14);
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 15
    );
    let control = FxRateRepository::control(fixture.database()).await.unwrap();
    FxRateRepository::manual(
        fixture.database(),
        control.pair(),
        FxFactCandidate::manual(FxRatio::try_new(1, 3).unwrap(), Some("later operator rate"))
            .unwrap(),
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let historical = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        record.summary.record.request_id,
    )
    .await
    .unwrap();
    assert_eq!(historical.summary.data.primary_usd_amount_picos, 14);
    assert_eq!(upstream.requests().await.len(), 2);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn post_dispatch_bad_image_is_unknown_exposure_not_free() {
    for (channel, name) in [(ChannelType::Xai, "xai"), (ChannelType::NewApi, "newapi")] {
        let upstream =
            MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"QUE="}],"cost":0})).await;
        let fixture = ImageRouterFixture::new(
            &format!("{name}-bad-image-billing.sqlite"),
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
            .assert_native_terminal(&request_id, "IMAGE_GENERATION", "ERROR", true)
            .await;
        let record = cyder_database::query::RequestQueryRepository::get_detail(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        assert!(record.billing.images.clone().is_empty());
        assert!(
            record.summary.data.pricing_flags & 2 != 0,
            "{name}: missing quantity impact stays explicit"
        );
        assert!(
            record
                .billing
                .usage
                .iter()
                .any(|q| q.quantity.is_none() && q.unknown_reason.is_some()),
            "{name}: actual unknown quantities remain visible"
        );
        assert_ne!(record.summary.data.primary_amount_picos, 7);
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.amounts().available(), before.amounts().available());
        assert_eq!(after.revision(), before.revision());
        assert_eq!(after.amounts().consumed(), before.amounts().consumed());
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}
