use super::*;
use crate::service::admin::rate_card::CreatePricingAdjustmentInput;
use crate::service::request_evidence::{
    RequestRecordPersistedContext, RequestRecordPersistedSink, RequestRecordPersistedSinkError,
};
use cyder_database::{credit_account::CreditAccountRepository, statistics::StatisticsRepository};
use cyder_domain::cost::rate_card::ChargeTrigger;
use cyder_domain::cost::rate_card::v5::ScheduledPricingV5;

pub(super) async fn native_debits(fixture: &ImageRouterFixture, request_id: &str) -> Vec<i64> {
    let page = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
        fixture.database(),
        fixture.downstream_user_id(),
        i64::MAX,
        None,
        100,
    )
    .await
    .unwrap();
    assert!(
        page.next.is_none(),
        "the owned fixture ledger fits one bounded page"
    );
    page.items
        .iter()
        .filter(|entry| {
            entry.request_id.as_deref() == Some(request_id)
                && entry.kind == cyder_domain::credit::CreditTransactionKind::CostDebit
        })
        .map(|entry| entry.amount_picos)
        .collect()
}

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

pub(super) fn statistics_usd(page: &Value) -> String {
    page["selected_money"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row["usd_amount_picos"]
                .as_str()
                .unwrap()
                .parse::<u128>()
                .unwrap()
        })
        .sum::<u128>()
        .to_string()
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
    assert_eq!(
        fixture.database.statistics_schema_epoch(),
        0,
        "Current facts do not install historical projection adjuncts"
    );
    // Native custom time is second-precise. Let the final seeded second close.
    let end_ms = (end_ms + 999) / 1000 * 1000;
    let wait = end_ms - chrono::Utc::now().timestamp_millis();
    if wait > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
    }
    let local = |ms| {
        chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string()
    };
    let body = json!({"time":{"kind":"CUSTOM","start_local":local(start_ms/1000*1000),"end_local":local(end_ms)},"as_of_ms":end_ms,"filters":filters,"view":view});
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/admin/statistics/current")
        .header(CONTENT_TYPE, "application/json")
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_301))));
    let response = crate::controller::create_application_router(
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
    let current = envelope["data"].clone();
    let field = match metric {
        "VALUATION" => "pricing",
        "COST" => "cost",
        "WALLET_DEBIT" => "wallet",
        other => panic!("unknown test money metric {other}"),
    };
    let model_body = {
        let mut body = body.clone();
        body["grouping"] = json!("PHYSICAL");
        body
    };
    let mut model_request = Request::builder()
        .method(Method::POST)
        .uri("/api/admin/statistics/models")
        .header(CONTENT_TYPE, "application/json")
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&model_body).unwrap()))
        .unwrap();
    model_request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31301))));
    let response = crate::controller::create_application_router(
        Arc::clone(&fixture.app_state),
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
    )
    .with_state(Arc::clone(&fixture.app_state))
    .oneshot(model_request)
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let models: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    json!({"selected_money":current["summary"]["money"][field],"current":current,"models":models["data"]})
}

struct FailingStatisticsSink;

#[async_trait::async_trait]
impl RequestRecordPersistedSink for FailingStatisticsSink {
    async fn on_request_record_persisted(
        &self,
        _context: RequestRecordPersistedContext,
    ) -> Result<(), RequestRecordPersistedSinkError> {
        Err(RequestRecordPersistedSinkError::StateSyncFailed)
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
            .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
            .await;
        let request = fixture.request_summary(&request_id).await;
        let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
            fixture.database(),
            request_id.clone(),
        )
        .await
        .unwrap();
        assert_eq!(saved.summary, request);
        assert!(saved.tools.is_empty());
        assert_eq!(request.data.primary_pricing_status, "RATED");
        assert_eq!(
            request.data.primary_pricing_currency_code.as_deref(),
            Some("USD")
        );
        assert_eq!(request.data.primary_amount_picos, 7);
        assert_eq!(
            saved.history.primary.as_ref().unwrap().accounting_mode,
            mode
        );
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
        assert_eq!(detail["record_format_version"], 24);
        assert_eq!(detail["primary_amount_picos"], "7");
        assert_eq!(
            detail["totals"]["money"]["cost"],
            if mode.includes_cost() {
                json!([{"currency":"USD","amount_picos":"7","usd_amount_picos":"7"}])
            } else {
                json!([])
            }
        );
        assert_eq!(
            detail["primary_cost_status"],
            if mode.includes_cost() {
                "RATED"
            } else {
                "NOT_BILLABLE"
            }
        );
        assert_eq!(
            detail["totals"]["wallet_amount_picos"],
            if mode.requires_wallet() { "7" } else { "0" }
        );
        assert_eq!(
            detail["totals"]["wallet_settlement_status"],
            if mode.requires_wallet() {
                "SETTLED"
            } else {
                "NOT_REQUIRED"
            }
        );
        if mode.requires_wallet() {
            assert_eq!(detail["wallet_currency_code"], "USD");
        } else {
            assert!(detail["wallet_currency_code"].is_null());
        }
        assert_eq!(
            native_debits(&fixture, &request_id).await.len(),
            usize::from(mode.requires_wallet())
        );
        if mode.requires_wallet() {
            debited += 7;
        }
        let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after.amounts().available(),
            before.amounts().available() - debited
        );
        assert_eq!(
            after.amounts().consumed(),
            before.amounts().consumed() + debited
        );
        assert_eq!(
            after.amounts().unknown_exposure_count(),
            before.amounts().unknown_exposure_count()
        );
        assert_eq!(upstream.requests().await.len(), index + 1);
    }
    assert_eq!(debited, 14);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("proxy accounting statistics password")
        .await
        .unwrap();
    let access = &tokens.access_token;
    let valuation = manager_usage(&fixture, access, start_ms, end_ms, "VALUATION", json!({})).await;
    assert_eq!(valuation["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(valuation["current"]["summary"]["requests"]["success"], "4");
    assert_eq!(super::accounting::statistics_usd(&valuation), "28");
    assert_eq!(
        valuation["models"]["items"][0]["current"]["requests"]["total"],
        "4"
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
    assert_eq!(user["current"]["summary"]["requests"]["total"], "4");
    let cost = manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({})).await;
    assert_eq!(cost["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(super::accounting::statistics_usd(&cost), "14");
    let wallet = manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(wallet["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(super::accounting::statistics_usd(&wallet), "14");
    let debit_only = manager_usage(
        &fixture,
        access,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(debit_only["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(super::accounting::statistics_usd(&debit_only), "14");
    let cost_only = manager_usage(&fixture, access, start_ms, end_ms, "COST", json!({})).await;
    assert_eq!(cost_only["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(super::accounting::statistics_usd(&cost_only), "14");
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn adjusted_v4_rate_card_flows_through_wallet_cost_and_manager_statistics() {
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
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = fixture.request_summary(&request_id).await;
    let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    assert_eq!(saved.summary, record);
    assert!(saved.tools.is_empty());
    let (_, version) =
        cyder_database::catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5::get_version(
            fixture.database(),
            saved.billing.rate_card_version_id.unwrap().get(),
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    assert_eq!(version.pricing_schema_version, 5);
    assert_eq!(record.data.primary_amount_picos, 5);
    assert!(
        saved
            .history
            .primary
            .as_ref()
            .unwrap()
            .accounting_mode
            .requires_wallet()
    );
    assert!(
        saved
            .history
            .primary
            .as_ref()
            .unwrap()
            .accounting_mode
            .includes_cost()
    );
    assert_eq!(saved.billing.adjustment_factor_ppm, Some(500_000));
    assert_eq!(
        saved
            .billing
            .images
            .iter()
            .filter_map(|i| i.price.as_ref())
            .chain(saved.billing.usage.iter().filter_map(|q| q.price.as_ref()))
            .map(|p| p.amount_picos.get())
            .sum::<i64>(),
        10
    );
    assert_eq!(saved.summary.data.primary_amount_picos, 5);
    assert_eq!(native_debits(&fixture, &request_id).await.len(), 1);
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
        .bootstrap_admin("adjusted accounting statistics password")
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
        assert_eq!(page["current"]["summary"]["requests"]["total"], "1");
        assert_eq!(super::accounting::statistics_usd(&page), "5", "{metric}");
    }
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn current_v4_calendar_card_executes_under_all_accounting_modes() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chat-v2", "object":"chat.completion", "created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "accounting-v4-calendar-periodic.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (schedule_id, _, _) = super::r_periodic_boundary::install_periodic_card(&fixture).await;
    let profile = |amount_picos| PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items: vec![PriceItemV5 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV5::Flat { amount_picos },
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
        .create_v5(CreateRateCardV5Input {
            name: "current V4 separate calendar".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: "USD".into(),
            effective_from,
            schedule_id: Some(schedule_id),
            pricing: PricingPayloadV5 {
                standard: None,
                scheduled: Some(ScheduledPricingV5 {
                    default_profile: profile(10),
                    alternate_profile: profile(20),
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
                expected_revision: 1,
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
            json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":"current calendar schedule"}]}),
        ).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{mode:?}: {body}");
        fixture
            .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = fixture.request_summary(&request_id).await;
        let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
            fixture.database(),
            request_id.clone(),
        )
        .await
        .unwrap();
        assert_eq!(saved.summary, record);
        assert!(saved.tools.is_empty());
        let (card_root,card_version)=cyder_database::catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5::get_version(fixture.database(),saved.billing.rate_card_version_id.unwrap().get(),chrono::Utc::now().timestamp_millis()).await.unwrap();
        assert_eq!(card_root.id, card.id);
        assert_eq!(card_version.pricing_schema_version, 5);
        assert_eq!(card_version.schedule_id, Some(schedule_id));
        let schedule = saved.billing.schedule.as_ref().unwrap();
        let (schedule_root, _) =
            cyder_database::pricing_schedule::PricingScheduleRepository::get_version(
                fixture.database(),
                schedule.schedule_version_id.get(),
                chrono::Utc::now().timestamp_millis(),
            )
            .await
            .unwrap();
        assert_eq!(schedule_root.id, schedule_id);
        assert!(schedule.matched, "saved alternate calendar branch");
        assert_eq!(record.data.primary_amount_picos, 20);
        assert_eq!(saved.summary.data.primary_amount_picos, 20);
        assert_eq!(
            saved.history.primary.as_ref().unwrap().accounting_mode,
            mode
        );
        assert_eq!(
            native_debits(&fixture, &request_id).await.len(),
            usize::from(mode.requires_wallet())
        );
        assert_eq!(upstream.requests().await.len(), index + 1);
    }
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 40
    );
    assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 40);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("current v4 statistics password")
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
        assert_eq!(page["current"]["summary"]["requests"]["total"], "4");
        assert_eq!(super::accounting::statistics_usd(&page), amount);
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
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = fixture.request_summary(&request_id).await;
    let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    assert_eq!(saved.summary, record);
    assert!(saved.tools.is_empty());
    assert_eq!(record.data.primary_pricing_status, "UNRATED");
    assert_eq!(record.data.primary_amount_picos, 0);
    let mode = saved.history.primary.as_ref().unwrap().accounting_mode;
    assert!(!mode.requires_wallet());
    assert!(mode.includes_cost());
    assert_eq!(saved.billing.rate_card_version_id, None);
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.amounts().available(), before.amounts().available());
    assert_eq!(after.amounts().consumed(), before.amounts().consumed());
    assert_eq!(
        after.amounts().unknown_exposure_count(),
        before.amounts().unknown_exposure_count()
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("unpriced accounting statistics password")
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
    assert_eq!(page["current"]["summary"]["requests"]["total"], "1");
    assert_eq!(super::accounting::statistics_usd(&page), "0");
    assert!(
        page["current"]["summary"]["money"]["cost"]
            .as_array()
            .unwrap()
            .is_empty(),
        "unpriced owners contribute no invented amount"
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
        .create_v5(CreateRateCardV5Input {
            name: "future wallet rate card".into(),
            description: None,
            scene: BillingScene::ImageGeneration,
            currency_code: "USD".into(),
            effective_from: chrono::Utc::now().timestamp_millis() + 60_000,
            schedule_id: None,
            pricing: PricingPayloadV5 {
                standard: Some(PriceProfileV5 {
                    tier_mode: TierModeV5::None,
                    base: PriceBandV5 {
                        min_basis_quantity: 0,
                        items: vec![PriceItemV5 {
                            selector: PriceSelectorV2::Usage {
                                key: IMAGE_OUTPUT_FINAL,
                            },
                            unit_price: UnitPriceV5::Flat { amount_picos: 7 },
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
        .assert_v24(&request_id, "IMAGE_GENERATION", "ERROR", false)
        .await;
    let record = fixture.request_summary(&request_id).await;
    assert_eq!(
        record.record.error_code.as_deref(),
        Some("service_unavailable")
    );
    assert_eq!(
        serde_json::to_value(
            fixture
                .committed_terminal(&request_id)
                .await
                .input()
                .data
                .detail_json
                .terminal_stage
        )
        .unwrap(),
        "PRE_DISPATCH"
    );
    assert!(upstream.requests().await.is_empty());
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.amounts().available(), before.amounts().available());
    assert_eq!(after.amounts().consumed(), before.amounts().consumed());
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn failed_statistics_sink_does_not_rollback_v21_evidence_or_wallet_debit() {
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
        .assert_v24(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let graph = fixture.committed_terminal(&request_id).await;
    assert_eq!(graph.input().data.record_format_version, 24);
    assert!(
        graph
            .input()
            .data
            .accounting_flags
            .contains(cyder_domain::request_evidence::v24::AccountingFlagsV24::COST_INCLUDED)
    );
    assert_eq!(graph.input().data.primary_amount_picos.get(), 7);
    assert_eq!(graph.input().data.primary_wallet_amount_picos.get(), 7);
    let audit = cyder_database::credit_account::v2::WalletRepositoryV2::audit(
        fixture.database(),
        before.user_id(),
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    assert!(!audit.changed);
    assert_eq!(audit.request_count, 1);
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 7
    );
    assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 7);
    assert_eq!(
        fixture
            .app_state
            .evidence_writer()
            .snapshot()
            .notification_failed,
        1
    );
    assert_eq!(upstream.requests().await.len(), 1);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("sink repair statistics password")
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
    assert_eq!(page["current"]["summary"]["requests"]["total"], "1");
    assert_eq!(super::accounting::statistics_usd(&page), "7");
    let repaired = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(repaired.amounts().available(), after.amounts().available());
    assert_eq!(repaired.amounts().consumed(), after.amounts().consumed());
    fixture.close().await;
    upstream.stop().await;
}
