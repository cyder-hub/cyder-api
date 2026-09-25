use super::*;
use crate::proxy::cancellation::{DispatchPermissionTestHook, ProxyCancellationContext};
use cyder_database::{
    catalog_v2::CatalogV2Repository, credit_account::CreditAccountRepository,
    pricing_schedule::PricingScheduleRepository, terminal_v19::TerminalStoreV19,
};
use cyder_domain::cost::{
    pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, MinuteIntervalV1, PricingScheduleAggregateV1,
        PricingSchedulePayloadV1, PricingScheduleRootV1, PricingScheduleVersionV1,
        ValidatedPricingScheduleV1,
    },
    rate_card::{
        ChargeTrigger, CurrencyCode,
        v2::RateCardRootV2,
        v3::{
            PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
            ScheduledPricingV3, ValidatedPricingPayloadV3,
        },
    },
};

pub(super) fn profile(amount_picos: i64) -> PriceProfileV2 {
    PriceProfileV2 {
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
    }
}

pub(super) fn schedule_payload(exclude_today: bool) -> ValidatedPricingScheduleV1 {
    let today = chrono::Utc::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string();
    ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
        timezone: "UTC".into(),
        rules: vec![BaseRuleV1 {
            rule_key: "all".into(),
            name: "All".into(),
            day_kind: BaseDayKindV1::EveryDay,
            intervals: vec![MinuteIntervalV1 {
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
        PricingScheduleAggregateV1 {
            root: PricingScheduleRootV1 {
                id: schedule_id,
                name_key: "route-periodic".into(),
                name: "Route periodic".into(),
                description: None,
                current_version_id: Some(schedule_version_id),
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersionV1 {
                id: schedule_version_id,
                schedule_id,
                version_no: 1,
                effective_from: 20,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,
                schema_version: 1,
                canonical_payload: first.canonical().into(),
                payload_digest: first.digest(),
            }],
        },
        10,
    )
    .await
    .unwrap();
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(20),
                alternate_profile: profile(30),
                schedule_id,
            }),
        },
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card_v3(
        runtime,
        RateCardAggregateMixed {
            root: RateCardRootV2 {
                id: card_id,
                name_key: "route-periodic-card".into(),
                name: "Route periodic card".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current_version_id: card_version_id,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: card_version_id,
                rate_card_id: card_id,
                version_no: 1,
                effective_from: 20,
                pricing_schema_version: 3,
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            })],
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
    let before =
        CreditAccountRepository::load_by_api_key(fixture.database(), fixture.downstream_key_id)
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
            .assert_v19(request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let request = QueryV2Repository::get_request(fixture.database(), request_id.to_string())
            .await
            .unwrap();
        let components =
            QueryV2Repository::load_cost_components(fixture.database(), request.record_id)
                .await
                .unwrap();
        assert_eq!(components[0].source_amount_picos, Some(amount));
        assert_eq!(components[0].wallet_debit_enabled, debited);
        let selected = components[0].schedule.as_ref().unwrap();
        assert_eq!(selected.version_id, version_id);
        assert_eq!(selected.matched, matched);
        let graph = TerminalStoreV19::load_summary(fixture.database(), request_id.to_string())
            .await
            .unwrap();
        assert_eq!(graph.debit_count, i64::from(debited));
    }
    assert_eq!(upstream.requests().await.len(), 2);
    let after =
        CreditAccountRepository::load_by_api_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 30
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + 30
    );
    fixture.close().await;
    upstream.stop().await;
}
