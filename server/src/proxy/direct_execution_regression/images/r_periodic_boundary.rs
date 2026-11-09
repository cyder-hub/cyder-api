use super::*;
use crate::proxy::cancellation::{DispatchPermissionTestHook, ProxyCancellationContext};
use cyder_database::{
    catalog::rate_card::RateCardPricingRepository as RateCardJsonRepository,
    pricing_schedule::PricingScheduleRepository,
};
use cyder_domain::cost::{
    pricing_schedule::{
        BaseDayKind, BaseRule, MinuteInterval, PricingSchedulePayload, ValidatedPricingSchedule,
    },
    pricing_schedule::{PricingScheduleAggregate, PricingScheduleRoot, PricingScheduleVersion},
    rate_card::{
        ChargeTrigger, CurrencyCode,
        {
            RateCardAggregate, RateCardRoot, RateCardVersion, ScheduledPricing,
            ValidatedPricingPayload,
        },
    },
};

pub(super) fn profile(amount_picos: i64) -> PriceProfile {
    PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![PriceItem {
                selector: PriceSelector::RequestCount,
                unit_price: UnitPrice::Flat { amount_picos },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    }
}

pub(super) fn schedule_payload(exclude_today: bool) -> ValidatedPricingSchedule {
    let today = chrono::Utc::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    ValidatedPricingSchedule::try_new(PricingSchedulePayload {
        timezone: "UTC".into(),
        rules: vec![BaseRule {
            rule_key: "all".into(),
            name: "All".into(),
            day_kind: BaseDayKind::EveryDay,
            intervals: vec![MinuteInterval {
                start_minute: 0,
                end_minute: 1440,
            }],
        }],
        include_dates: Vec::new(),
        exclude_dates: if exclude_today {
            vec![today]
        } else {
            Vec::new()
        },
    })
    .unwrap()
}

pub(super) async fn install_periodic_card(fixture: &ImageRouterFixture) -> (i64, i64, i64) {
    let runtime = fixture.database();
    let schedule_id = runtime.id_generator().generate_id();
    let schedule_version_id = runtime.id_generator().generate_id();
    let card_id = runtime.id_generator().generate_id();
    let card_version_id = runtime.id_generator().generate_id();
    let first = schedule_payload(false);
    PricingScheduleRepository::insert_with_initial_version(
        runtime,
        PricingScheduleAggregate {
            root: PricingScheduleRoot {
                id: schedule_id,
                name: "Route periodic".into(),
                description: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersion {
                id: schedule_version_id,
                schedule_id,
                effective_from: 20,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,

                canonical_payload: first.canonical().into(),
            }],
        },
        10,
    )
    .await
    .unwrap();
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(schedule_id),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: profile(20),
                alternate_profile: profile(30),
            }),
        },
    )
    .unwrap();
    RateCardJsonRepository::insert_with_initial_version(
        runtime,
        RateCardAggregate {
            root: RateCardRoot {
                id: card_id,
                name_key: "route periodic card".into(),
                name: "Route periodic card".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: card_version_id,
                rate_card_id: card_id,
                effective_from: 20,

                schedule_id: Some(schedule_id),
                pricing_payload: pricing.canonical().into(),

                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        10,
    )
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
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(card_id),
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    (schedule_id, schedule_version_id, card_id)
}

#[tokio::test]
async fn periodic_publication_reprices_waiting_send_but_not_inflight_stream() {
    let sse = concat!(
        "data: {\"id\":\"chat-periodic\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chat-periodic\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"upstream-image-model\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":2,\"completion_tokens\":1,\"total_tokens\":3}}\n\n",
        "data: [DONE]\n\n"
    );
    let upstream =
        MockUpstream::spawn_raw("text/event-stream", Bytes::from_static(sse.as_bytes())).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "periodic-dispatch-publication.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (schedule_id, old_version_id, card_id) = install_periodic_card(&fixture).await;
    let before = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let body = json!({"model": fixture.requested_model(), "stream": true,
        "messages": [{"role": "user", "content": "hello"}]});
    let (inflight_response, inflight_id) = fixture
        .post_json("/openai/v1/chat/completions", body.clone())
        .await;
    assert_eq!(inflight_response.status(), StatusCode::OK);
    let current = fixture
        .app_state
        .admin()
        .model
        .get_model_detail(fixture.physical_model_id)
        .await
        .unwrap();
    let current_profile = current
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
                expected_revision: current_profile.revision,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::CostOnly,
                    rate_card_id: Some(card_id),
                },
            },
        )
        .await
        .unwrap();

    let hook = DispatchPermissionTestHook::default();
    let cancellation =
        ProxyCancellationContext::new().with_dispatch_permission_test_hook(hook.clone());
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/openai/v1/chat/completions")
        .header(CONTENT_TYPE, "application/json")
        .header(
            "authorization",
            format!("Bearer {}", fixture.downstream_key),
        )
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    request.extensions_mut().insert(cancellation);
    request.extensions_mut().insert(ConnectInfo(
        "127.0.0.1:31002".parse::<SocketAddr>().unwrap(),
    ));
    let router = create_proxy_router_for_app_state(
        Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        &fixture.app_state,
    )
    .with_state(Arc::clone(&fixture.app_state));
    let waiting = tokio::spawn(async move { router.oneshot(request).await.unwrap() });
    hook.wait_until_reached().await;

    let catalog = fixture.app_state.catalog();
    let fence = catalog.begin_pricing_schedule_mutation(schedule_id).await;
    let aggregate = PricingScheduleRepository::get(fixture.database(), schedule_id, 10)
        .await
        .unwrap();
    let new_version_id = fixture.database().id_generator().generate_id();
    let effective_from = chrono::Utc::now().timestamp_millis().saturating_sub(1);
    let published_at = effective_from.saturating_sub(1);
    let plan = aggregate
        .plan_version(
            0,
            new_version_id,
            effective_from,
            schedule_payload(true),
            published_at,
        )
        .unwrap();
    PricingScheduleRepository::commit_version(fixture.database(), schedule_id, plan, published_at)
        .await
        .unwrap();
    catalog
        .finish_pricing_schedule_mutation_committed(fence, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    hook.release();

    let waiting_response = waiting.await.unwrap();
    assert_eq!(waiting_response.status(), StatusCode::OK);
    let waiting_id = waiting_response
        .headers()
        .get(&X_REQUEST_ID)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(consume(waiting_response).await.0, StatusCode::OK);
    assert_eq!(consume(inflight_response).await.0, StatusCode::OK);
    for (request_id, version_id, amount, matched, debited) in [
        (&waiting_id, new_version_id, 20, false, false),
        (&inflight_id, old_version_id, 30, true, true),
    ] {
        fixture
            .assert_native_terminal(request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let saved = cyder_database::query::RequestQueryRepository::get_detail(
            fixture.database(),
            request_id.to_string(),
        )
        .await
        .unwrap();
        assert!(saved.tools.is_empty());
        assert_eq!(saved.summary.data.primary_amount_picos, amount);
        assert_eq!(saved.summary.data.primary_amount_picos, amount);
        assert_eq!(
            saved
                .history
                .primary
                .as_ref()
                .unwrap()
                .accounting_mode
                .requires_wallet(),
            debited
        );
        let selected = saved.billing.schedule.as_ref().unwrap();
        assert_eq!(selected.schedule_version_id.get(), version_id);
        assert_eq!(selected.matched, matched);
        assert_eq!(
            super::accounting::native_debits(&fixture, request_id).await,
            if debited { vec![-amount] } else { vec![] }
        );
    }
    assert_eq!(upstream.requests().await.len(), 2);
    let after = super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 30
    );
    assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 30);
    fixture.close().await;
    upstream.stop().await;
}
