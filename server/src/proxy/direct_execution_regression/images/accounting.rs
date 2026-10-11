use super::*;
use crate::service::admin::rate_card::CreatePricingAdjustmentInput;
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::{
    credit_account::CreditAccountRepository, statistics::StatisticsRepository,
    terminal_v19::TerminalStoreV19,
};
use cyder_domain::cost::rate_card::ChargeTrigger;
use cyder_domain::cost::rate_card::v2::{DaySelectorV2, ScheduleWindowV2, ScheduledPricingV2};

pub(super) async fn manager_usage(
    fixture: &ImageRouterFixture,
    token: &str,
    start_ms: i64,
    end_ms: i64,
    metric: &str,
    filters: Value,
) -> Value {
    manager_usage_view(fixture, token, start_ms, end_ms, metric, filters, "REQUEST").await
}

pub(super) async fn manager_component_usage(
    fixture: &ImageRouterFixture,
    token: &str,
    start_ms: i64,
    end_ms: i64,
    metric: &str,
    filters: Value,
) -> Value {
    manager_usage_view(
        fixture,
        token,
        start_ms,
        end_ms,
        metric,
        filters,
        "COMPONENT",
    )
    .await
}

pub(super) fn statistics_money(page: &Value) -> &Value {
    let field = match page["metric"].as_str().expect("statistics metric") {
        "VALUATION" => "valuation",
        "COST" => "cost",
        "WALLET_DEBIT" => "wallet_usd",
        other => panic!("unexpected statistics metric {other}"),
    };
    &page["current"]["totals"][field]
}

async fn manager_usage_view(
    fixture: &ImageRouterFixture,
    token: &str,
    start_ms: i64,
    end_ms: i64,
    metric: &str,
    filters: Value,
    view: &str,
) -> Value {
    if fixture.database.statistics_schema_epoch() < 3 {
        user_transition::install_current_statistics_for_test(&fixture.database).await;
        fixture
            .app_state
            .metrics()
            .start_statistics_rebuild()
            .await
            .unwrap();
        crate::service::metrics::drain_statistics_for_test(
            &fixture.database,
            fixture.app_state.metrics(),
        )
        .await;
    }
    let body = json!({
        "range": { "start_ms": start_ms, "end_ms": end_ms },
        "filters": filters,
        "metric": metric,
        "view": view,
    });
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/manager/api/statistics/usage")
        .header(CONTENT_TYPE, "application/json")
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_301))));
    let response = crate::controller::create_manager_router(
        Arc::clone(&fixture.app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(&fixture.app_state))
    .oneshot(request)
    .await
    .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let envelope: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::OK, "{envelope}");
    assert_eq!(envelope["code"], 0);
    envelope["data"].clone()
}

struct FailingStatisticsSink;

#[async_trait::async_trait]
impl RequestRecordPersistedSink for FailingStatisticsSink {
    async fn on_request_record_persisted(
        &self,
        _context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        Err(RequestRecordPersistedSinkError::IngestFailed)
    }
}

#[tokio::test]
async fn four_accounting_policies_keep_valuation_equal_and_debit_only_wallet_modes() {
    let upstream = MockUpstream::spawn(json!({"created": 1, "data": [{"b64_json":"AA=="}]})).await;
    let fixture = ImageRouterFixture::new(
        "accounting-policy-proxy.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.make_image_generation_metered(7).await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let mut debited = 0;
    for (index, mode) in AccountingMode::ALL.into_iter().enumerate() {
        let detail = fixture
            .app_state
            .admin()
            .model
            .get_model_detail(fixture.physical_model_id)
            .await
            .unwrap();
        let profile = detail
            .model
            .billing_profiles
            .iter()
            .find(|p| p.scene == BillingScene::ImageGeneration)
            .unwrap();
        let previous_generation = fixture.app_state.catalog().accounting_generation();
        let updated = fixture
            .app_state
            .admin()
            .model
            .update_billing_profile(
                fixture.physical_model_id,
                BillingScene::ImageGeneration,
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
        assert_eq!(updated.accounting_mode, mode);
        assert!(fixture.app_state.catalog().accounting_generation() > previous_generation);
        let cached = fixture
            .app_state
            .catalog()
            .get_model_by_id(fixture.physical_model_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            cached
                .billing_profile(BillingScene::ImageGeneration)
                .unwrap()
                .accounting_mode,
            mode
        );
        let (response, request_id) = fixture
            .post_json(
                "/openai/images/generations",
                json!({"model": fixture.requested_model, "prompt": "accounting matrix"}),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{mode:?}: {body}");
        fixture
            .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let request = fixture.request_summary(&request_id).await;
        let costs = QueryV2Repository::load_cost_components(fixture.database(), request.record_id)
            .await
            .unwrap();
        assert_eq!(costs.len(), 1);
        assert_eq!(costs[0].rating_status, "RATED");
        assert_eq!(costs[0].source_currency_code.as_deref(), Some("USD"));
        assert_eq!(costs[0].source_amount_picos, Some(7));
        let graph = TerminalStoreV19::load_summary(fixture.database(), request_id.clone())
            .await
            .unwrap();
        let detail = serde_json::to_value(
            fixture
                .app_state
                .admin()
                .request_record
                .get(&request_id)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(detail["cost_components"][0]["valuation_amount_picos"], "7");
        assert_eq!(
            detail["cost_components"][0]["cost_attribution"],
            if mode.includes_cost() {
                "INCLUDED"
            } else {
                "EXCLUDED"
            }
        );
        assert_eq!(
            detail["cost_components"][0]["wallet_debit_enabled"],
            mode.requires_wallet()
        );
        if mode.requires_wallet() {
            assert_eq!(detail["wallet_debit"]["amount_picos"], "7");
            assert_eq!(detail["wallet_debit"]["account_currency_code"], "USD");
            assert_eq!(detail["wallet_debit"]["breakdown_complete"], true);
        } else {
            assert!(detail["wallet_debit"].is_null());
        }
        assert_eq!(graph.debit_count, i64::from(mode.requires_wallet()));
        assert_eq!(
            graph.settlement_schema_version,
            mode.requires_wallet().then_some(3)
        );
        if mode.requires_wallet() {
            debited += 7;
        }
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.projection.available_amount_picos,
            before.projection.available_amount_picos - debited
        );
        assert_eq!(
            after.projection.consumed_amount_picos,
            before.projection.consumed_amount_picos + debited
        );
        assert_eq!(
            after.projection.unknown_exposure_count,
            before.projection.unknown_exposure_count
        );
        assert_eq!(upstream.requests().await.len(), index + 1);
    }
    assert_eq!(debited, 14);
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
        .bootstrap("proxy accounting statistics password")
        .await
        .unwrap();
    let access = &tokens.access_token;
    let valuation = manager_usage(&fixture, access, start_ms, end_ms, "VALUATION", json!({})).await;
    assert_eq!(valuation["current"]["totals"]["requests"]["total"], 4);
    assert_eq!(valuation["current"]["totals"]["requests"]["success"], 4);
    assert_eq!(
        super::accounting::statistics_money(&valuation)["known_usd_picos"],
        "28"
    );
    assert_eq!(
        valuation["models"]["items"][0]["current"]["requests"]["total"],
        4
    );
    let user = manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "VALUATION",
        json!({"user_id":fixture.downstream_user_id}),
    )
    .await;
    assert_eq!(user["current"]["totals"]["requests"]["total"], 4);
    let cost = manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({})).await;
    assert_eq!(cost["current"]["totals"]["requests"]["total"], 4);
    assert_eq!(
        super::accounting::statistics_money(&cost)["known_usd_picos"],
        "14"
    );
    let wallet = manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(wallet["current"]["totals"]["requests"]["total"], 4);
    assert_eq!(
        super::accounting::statistics_money(&wallet)["known_usd_picos"],
        "14"
    );
    let debit_only = manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(debit_only["current"]["totals"]["requests"]["total"], 4);
    assert_eq!(
        debit_only["current"]["totals"]["wallet"]["currencies"]["USD"]["known_requests"],
        2
    );
    assert_eq!(
        debit_only["current"]["totals"]["wallet"]["excluded_requests"],
        2
    );
    assert_eq!(
        super::accounting::statistics_money(&debit_only)["known_usd_picos"],
        "14"
    );
    let cost_only = manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({})).await;
    assert_eq!(cost_only["current"]["totals"]["requests"]["total"], 4);
    assert_eq!(
        super::accounting::statistics_money(&cost_only)["known_usd_components"],
        2
    );
    assert_eq!(
        super::accounting::statistics_money(&cost_only)["excluded_components"],
        2
    );
    assert_eq!(
        super::accounting::statistics_money(&cost_only)["known_usd_picos"],
        "14"
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn adjusted_v2_rate_card_flows_through_wallet_cost_and_manager_statistics() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"AA=="}]})).await;
    let fixture = ImageRouterFixture::new(
        "accounting-adjusted-v2-proxy.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.make_image_generation_metered(10).await;
    let starts_at = chrono::Utc::now().timestamp_millis() + 100;
    fixture
        .app_state
        .admin()
        .rate_card
        .create_adjustment(CreatePricingAdjustmentInput {
            model_id: fixture.physical_model_id,
            name: "half-price accounting matrix".into(),
            description: None,
            factor_ppm: 500_000,
            starts_at,
            ends_at: starts_at + 60_000,
        })
        .await
        .unwrap();
    let wait_ms = starts_at
        .saturating_sub(chrono::Utc::now().timestamp_millis())
        .saturating_add(5);
    tokio::time::sleep(Duration::from_millis(
        u64::try_from(wait_ms).unwrap_or_default(),
    ))
    .await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"adjusted accounting"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = fixture.request_summary(&request_id).await;
    let components = QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].rate_card_schema_version, Some(2));
    assert_eq!(components[0].source_amount_picos, Some(5));
    assert!(components[0].wallet_debit_enabled);
    assert_eq!(
        components[0].cost_attribution,
        cyder_domain::cost::accounting::CostAttribution::Included
    );
    let graph = TerminalStoreV19::load_summary(fixture.database(), request_id)
        .await
        .unwrap();
    assert_eq!(graph.debit_count, 1);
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
        .bootstrap("adjusted accounting statistics password")
        .await
        .unwrap();
    for metric in ["VALUATION", "COST", "WALLET_DEBIT"] {
        let page = manager_usage(
            &fixture,
            &tokens.access_token,
            start_ms,
            end_ms,
            metric,
            json!({}),
        )
        .await;
        assert_eq!(page["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&page)["known_usd_picos"],
            "5",
            "{metric}"
        );
    }
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn retained_inline_v2_periodic_card_remains_executable_under_all_accounting_modes() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chat-v2", "object":"chat.completion", "created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "accounting-inline-v2-periodic.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let profile = |amount_picos| PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV2::Flat {
                    amount_picos,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    };
    let effective_from = chrono::Utc::now().timestamp_millis() + 100;
    let card = fixture
        .app_state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "retained inline periodic V2".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: "USD".into(),
            effective_from,
            pricing: PricingPayloadV2 {
                standard: None,
                scheduled: Some(ScheduledPricingV2 {
                    default_profile: profile(10),
                    alternate_profile: profile(20),
                    timezone: "UTC".into(),
                    windows: vec![ScheduleWindowV2 {
                        day_selector: DaySelectorV2::EveryDay,
                        start_minute: 0,
                        end_minute: 1_440,
                    }],
                }),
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
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::CostOnly,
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
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    for (index, mode) in AccountingMode::ALL.into_iter().enumerate() {
        let detail = fixture
            .app_state
            .admin()
            .model
            .get_model_detail(fixture.physical_model_id)
            .await
            .unwrap();
        let profile = detail
            .model
            .billing_profiles
            .iter()
            .find(|profile| profile.scene == BillingScene::Conversation)
            .unwrap();
        fixture
            .app_state
            .admin()
            .model
            .update_billing_profile(
                fixture.physical_model_id,
                BillingScene::Conversation,
                UpdateBillingProfileInput {
                    expected_revision: profile.revision,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: mode,
                        rate_card_id: Some(card.id),
                    },
                },
            )
            .await
            .unwrap();
        let (response, request_id) = fixture.post_json(
            "/openai/v1/chat/completions",
            json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":"old inline schedule"}]}),
        ).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{mode:?}: {body}");
        fixture
            .assert_v20(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = fixture.request_summary(&request_id).await;
        let costs = QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
            .await
            .unwrap();
        assert_eq!(costs.len(), 1);
        assert_eq!(costs[0].rate_card_id, Some(card.id));
        assert_eq!(costs[0].rate_card_schema_version, Some(2));
        assert_eq!(
            costs[0].price_profile.as_deref(),
            Some("PERIODIC_ALTERNATE")
        );
        assert!(costs[0].schedule.is_none());
        assert_eq!(costs[0].source_amount_picos, Some(20));
        assert_eq!(costs[0].wallet_debit_enabled, mode.requires_wallet());
        assert_eq!(
            costs[0].cost_attribution,
            if mode.includes_cost() {
                cyder_domain::cost::accounting::CostAttribution::Included
            } else {
                cyder_domain::cost::accounting::CostAttribution::Excluded
            },
        );
        let summary = TerminalStoreV19::load_summary(fixture.database(), request_id)
            .await
            .unwrap();
        assert_eq!(summary.debit_count, i64::from(mode.requires_wallet()));
        assert_eq!(upstream.requests().await.len(), index + 1);
    }
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 40
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + 40
    );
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
        .bootstrap("inline v2 statistics password")
        .await
        .unwrap();
    for (metric, amount) in [("VALUATION", "80"), ("COST", "40"), ("WALLET_DEBIT", "40")] {
        let page = manager_usage(
            &fixture,
            &tokens.access_token,
            start_ms,
            end_ms,
            metric,
            json!({}),
        )
        .await;
        assert_eq!(page["current"]["totals"]["requests"]["total"], 4);
        assert_eq!(
            super::accounting::statistics_money(&page)["known_usd_picos"],
            amount
        );
    }
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn cost_only_without_rate_card_dispatches_and_keeps_amount_unknown() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"AA=="}]})).await;
    let fixture = ImageRouterFixture::new(
        "accounting-cost-only-no-card.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"unpriced non-wallet"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = fixture.request_summary(&request_id).await;
    let components = QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].rating_status, "UNRATED");
    assert_eq!(components[0].source_amount_picos, None);
    assert!(!components[0].wallet_debit_enabled);
    assert_eq!(
        components[0].cost_attribution,
        cyder_domain::cost::accounting::CostAttribution::Included
    );
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos
    );
    assert_eq!(
        after.projection.unknown_exposure_count,
        before.projection.unknown_exposure_count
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
        .bootstrap("unpriced accounting statistics password")
        .await
        .unwrap();
    let page = manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "COST",
        json!({}),
    )
    .await;
    assert_eq!(page["current"]["totals"]["requests"]["total"], 1);
    assert_eq!(
        super::accounting::statistics_money(&page)["known_usd_picos"],
        "0"
    );
    assert_eq!(
        super::accounting::statistics_money(&page)["complete"],
        false
    );
    assert!(
        super::accounting::statistics_money(&page)["unknown_amount_components"]
            .as_u64()
            .unwrap()
            > 0
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn wallet_only_without_effective_rate_card_rejects_before_upstream_dispatch() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"AA=="}]})).await;
    let fixture = ImageRouterFixture::new(
        "accounting-wallet-only-no-card.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let detail = fixture
        .app_state
        .admin()
        .model
        .get_model_detail(fixture.physical_model_id)
        .await
        .unwrap();
    let profile = detail
        .model
        .billing_profiles
        .iter()
        .find(|profile| profile.scene == BillingScene::ImageGeneration)
        .unwrap();
    assert_eq!(profile.accounting_mode, AccountingMode::CostOnly);
    assert!(profile.rate_card_id.is_none());
    let card = fixture
        .app_state
        .admin()
        .rate_card
        .create(CreateRateCardInput {
            name: "future wallet rate card".into(),
            description: None,
            scene: BillingScene::ImageGeneration,
            currency_code: "USD".into(),
            effective_from: chrono::Utc::now().timestamp_millis() + 60_000,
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
                expected_revision: profile.revision,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletOnly,
                    rate_card_id: Some(card.id),
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    let cached = fixture
        .app_state
        .catalog()
        .get_model_by_id(fixture.physical_model_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        cached
            .billing_profile(BillingScene::ImageGeneration)
            .unwrap()
            .accounting_mode,
        AccountingMode::WalletOnly
    );
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"missing wallet card"}),
        )
        .await;
    let (status, _) = consume(response).await;
    assert!(status.is_server_error(), "{status}");
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    let record = fixture.request_summary(&request_id).await;
    assert_eq!(record.error_code.as_deref(), Some("service_unavailable"));
    assert_eq!(record.terminal_stage, "PRE_DISPATCH");
    assert!(upstream.requests().await.is_empty());
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn failed_statistics_sink_does_not_rollback_v20_evidence_or_wallet_debit() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":"AA=="}]})).await;
    let fixture = ImageRouterFixture::new(
        "accounting-sink-failure.sqlite",
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.make_image_generation_metered(7).await;
    fixture
        .app_state
        .test_persisted_sink()
        .install_observer(Arc::new(FailingStatisticsSink));
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let start_ms = chrono::Utc::now().timestamp_millis() - 5_000;
    let (response, request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"sink failure"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_v20(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let graph = TerminalStoreV19::load_summary(fixture.database(), request_id)
        .await
        .unwrap();
    assert_eq!(
        (
            graph.evidence_schema_version,
            graph.cost_schema_version,
            graph.settlement_schema_version,
            graph.debit_count
        ),
        (20, Some(6), Some(3), 1)
    );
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
    assert_eq!(
        fixture
            .app_state
            .evidence_writer()
            .snapshot()
            .notification_failed,
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let (first, second) = tokio::join!(
        fixture.app_state.metrics().tick_statistics_worker(),
        fixture.app_state.metrics().tick_statistics_worker(),
    );
    assert_eq!(first.failed + second.failed, 0);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .admin()
        .auth
        .bootstrap("sink repair statistics password")
        .await
        .unwrap();
    let page = manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(page["current"]["totals"]["requests"]["total"], 1);
    assert_eq!(
        super::accounting::statistics_money(&page)["known_usd_picos"],
        "7"
    );
    let repaired = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        repaired.projection.available_amount_picos,
        after.projection.available_amount_picos
    );
    assert_eq!(
        repaired.projection.consumed_amount_picos,
        after.projection.consumed_amount_picos
    );
    fixture.close().await;
    upstream.stop().await;
}
