use super::r_periodic_boundary::{install_periodic_card, profile, schedule_payload};
use super::*;
use cyder_database::{
    catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5 as RateCardJsonRepository,
    pricing_schedule::PricingScheduleRepository, statistics::StatisticsRepository,
};
use cyder_domain::cost::rate_card::{
    CurrencyCode,
    v5::{
        RateCardAggregateV5, RateCardRootV5, RateCardVersionV5, ScheduledPricingV5,
        ValidatedPricingPayloadV5,
    },
};

async fn assert_persisted_price(
    fixture: &ImageRouterFixture,
    request_id: &str,
    card_id: i64,
    card_version_id: i64,
    schedule_id: i64,
    schedule_version_id: i64,
    schedule_digest: &str,
    amount_picos: i64,
    matched: bool,
) -> Vec<u8> {
    fixture
        .assert_v24(request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.to_owned(),
    )
    .await
    .unwrap();
    assert!(saved.tools.is_empty());
    assert_eq!(
        saved.billing.rate_card_version_id.unwrap().get(),
        card_version_id
    );
    let (card_root, card_version) = RateCardJsonRepository::get_version(
        fixture.database(),
        card_version_id,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    assert_eq!(card_root.id, card_id);
    assert_eq!(card_version.pricing_schema_version, 5);
    assert_eq!(card_version.schedule_id, Some(schedule_id));
    assert_eq!(saved.summary.data.primary_amount_picos, amount_picos);
    let schedule = saved
        .billing
        .schedule
        .as_ref()
        .expect("persisted schedule reference");
    assert_eq!(schedule.schedule_version_id.get(), schedule_version_id);
    assert_eq!(schedule.matched, matched);
    let (schedule_root, schedule_version) = PricingScheduleRepository::get_version(
        fixture.database(),
        schedule_version_id,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    assert_eq!(schedule_root.id, schedule_id);
    assert_eq!(schedule_version.payload_digest.to_hex(), schedule_digest);
    let charge = saved
        .billing
        .request_charge
        .as_ref()
        .expect("saved request charge");
    assert_eq!(charge.unit_amount_picos.get(), amount_picos);
    assert_eq!(charge.amount_picos.get(), amount_picos);
    assert_eq!(saved.summary.data.primary_amount_picos, amount_picos);
    assert_eq!(
        saved.summary.data.primary_wallet_settlement_status,
        "PARTIALLY_SETTLED"
    );
    assert_eq!(saved.summary.totals.wallet_amount_picos.get(), amount_picos);
    assert!(
        saved.summary.data.pricing_flags != 0,
        "unpriced tokens remain unknown"
    );
    assert_eq!(
        super::accounting::native_debits(fixture, request_id).await,
        vec![-amount_picos]
    );
    serde_json::to_vec(&saved.billing).unwrap()
}

#[tokio::test]
async fn two_rate_cards_share_schedule_publication_and_persist_distinct_frozen_evidence() {
    let upstream = MockUpstream::spawn(json!({
        "id":"chat-shared", "object":"chat.completion", "created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api(
        "periodic-pricing-shared-cards.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
    )
    .await;
    let (schedule_id, first_schedule_version_id, first_card_id) =
        install_periodic_card(&fixture).await;
    let runtime = fixture.database();
    let second_model_name = "periodic-shared-second";
    let second_requested_model = format!(
        "{}/{}",
        fixture.requested_model().split_once('/').unwrap().0,
        second_model_name
    );
    let second_model = fixture
        .app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id: fixture.provider_id,
            public_name: second_model_name.into(),
            upstream_model_name: "upstream-image-model".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
        })
        .await
        .unwrap();
    let second_card_id = runtime.id_generator().generate_id();
    let second_card_version_id = runtime.id_generator().generate_id();
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(schedule_id),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: profile(40),
                alternate_profile: profile(50),
            }),
        },
    )
    .unwrap();
    RateCardJsonRepository::insert_with_initial_version(
        runtime,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: second_card_id,
                name_key: "route periodic card second".into(),
                name: "Route periodic card second".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: second_card_version_id,
                rate_card_id: second_card_id,
                effective_from: 20,
                pricing_schema_version: 5,
                schedule_id: Some(schedule_id),
                pricing_payload: pricing.canonical().into(),
                payload_hash: pricing.digest(),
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
            second_model.id,
            BillingScene::Conversation,
            UpdateBillingProfileInput {
                expected_revision: 0,
                draft: ModelAccountingProfileDraft {
                    accounting_mode: AccountingMode::WalletAndCost,
                    rate_card_id: Some(second_card_id),
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    let first_card = RateCardJsonRepository::get(runtime, first_card_id, 10)
        .await
        .unwrap();
    let second_card = RateCardJsonRepository::get(runtime, second_card_id, 10)
        .await
        .unwrap();
    let first_card_version_id = first_card.versions[0].id;
    let first_card_digest = first_card.versions[0].payload_hash;
    let second_card_digest = second_card.versions[0].payload_hash;
    let first_schedule = PricingScheduleRepository::get(runtime, schedule_id, 10)
        .await
        .unwrap();
    let first_schedule_digest = first_schedule.versions[0].payload_digest.to_hex();

    let mut fingerprints = Vec::new();
    for (model_name, card_id, card_version_id, amount) in [
        (
            fixture.requested_model(),
            first_card_id,
            first_card_version_id,
            30,
        ),
        (
            second_requested_model.as_str(),
            second_card_id,
            second_card_version_id,
            50,
        ),
    ] {
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/chat/completions",
                json!({
                    "model":model_name,"messages":[{"role":"user","content":"hello"}]
                }),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{model_name}: {body}");
        fingerprints.push(
            assert_persisted_price(
                &fixture,
                &request_id,
                card_id,
                card_version_id,
                schedule_id,
                first_schedule_version_id,
                &first_schedule_digest,
                amount,
                true,
            )
            .await,
        );
    }

    let catalog = fixture.app_state.catalog();
    let fence = catalog.begin_pricing_schedule_mutation(schedule_id).await;
    let aggregate = PricingScheduleRepository::get(runtime, schedule_id, 10)
        .await
        .unwrap();
    let second_schedule_version_id = runtime.id_generator().generate_id();
    let effective_from = chrono::Utc::now().timestamp_millis().saturating_sub(1);
    let published_at = effective_from.saturating_sub(1);
    let plan = aggregate
        .plan_version(
            0,
            second_schedule_version_id,
            effective_from,
            schedule_payload(true),
            published_at,
        )
        .unwrap();
    PricingScheduleRepository::commit_version(runtime, schedule_id, plan, published_at)
        .await
        .unwrap();
    catalog
        .finish_pricing_schedule_mutation_committed(fence, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    let updated_schedule =
        PricingScheduleRepository::get(runtime, schedule_id, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap();
    let second_schedule_digest = updated_schedule.versions[1].payload_digest.to_hex();
    assert_eq!(
        RateCardJsonRepository::get(runtime, first_card_id, 10)
            .await
            .unwrap()
            .versions[0]
            .payload_hash,
        first_card_digest
    );
    assert_eq!(
        RateCardJsonRepository::get(runtime, second_card_id, 10)
            .await
            .unwrap()
            .versions[0]
            .payload_hash,
        second_card_digest
    );

    let mut last_prior_received_at = 0;
    for (index, (model_name, card_id, card_version_id, amount)) in [
        (
            fixture.requested_model(),
            first_card_id,
            first_card_version_id,
            20,
        ),
        (
            second_requested_model.as_str(),
            second_card_id,
            second_card_version_id,
            40,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/chat/completions",
                json!({
                    "model":model_name,"messages":[{"role":"user","content":"hello"}]
                }),
            )
            .await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{model_name}: {body}");
        let fingerprint = assert_persisted_price(
            &fixture,
            &request_id,
            card_id,
            card_version_id,
            schedule_id,
            second_schedule_version_id,
            &second_schedule_digest,
            amount,
            false,
        )
        .await;
        assert_ne!(fingerprint, fingerprints[index]);
        let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_request(
            fixture.database(),
            request_id,
        )
        .await
        .unwrap();
        last_prior_received_at = last_prior_received_at.max(record.record.received_at);
    }
    for card_id in [first_card_id, second_card_id] {
        let retained =
            RateCardJsonRepository::get(runtime, card_id, chrono::Utc::now().timestamp_millis())
                .await
                .unwrap();
        assert_eq!(retained.versions.len(), 1);
        assert_eq!(retained.versions[0].pricing_schema_version, 5);
        assert_eq!(retained.versions[0].schedule_id, Some(schedule_id));
    }

    let start_ms = (last_prior_received_at / 1000 + 1) * 1000;
    let remaining = start_ms - chrono::Utc::now().timestamp_millis();
    if remaining > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(remaining as u64)).await;
    }
    let mut mode_fingerprints = Vec::new();
    for mode in AccountingMode::ALL {
        let detail = fixture
            .app_state
            .admin()
            .model
            .get_model_detail(fixture.physical_model_id)
            .await
            .unwrap();
        let current = detail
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
                    expected_revision: current.revision,
                    draft: ModelAccountingProfileDraft {
                        accounting_mode: mode,
                        rate_card_id: Some(first_card_id),
                    },
                },
            )
            .await
            .unwrap();
        let (response, request_id) = fixture.post_json(
            "/openai/v1/chat/completions",
            json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":"mode check"}]}),
        ).await;
        let (status, body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{mode:?}: {body}");
        fixture
            .assert_v24(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let saved = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
            fixture.database(),
            request_id.clone(),
        )
        .await
        .unwrap();
        assert!(saved.tools.is_empty());
        assert_eq!(saved.summary.data.primary_amount_picos, 20);
        assert_eq!(
            saved.billing.rate_card_version_id.unwrap().get(),
            first_card_version_id
        );
        let (card_root, card_version) = RateCardJsonRepository::get_version(
            fixture.database(),
            first_card_version_id,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        assert_eq!(card_root.id, first_card_id);
        assert_eq!(card_version.pricing_schema_version, 5);
        let schedule = saved.billing.schedule.as_ref().unwrap();
        assert_eq!(
            schedule.schedule_version_id.get(),
            second_schedule_version_id
        );
        assert!(!schedule.matched);
        let (_, selected_schedule) = PricingScheduleRepository::get_version(
            fixture.database(),
            second_schedule_version_id,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
        assert_eq!(
            selected_schedule.payload_digest.to_hex(),
            second_schedule_digest
        );
        assert_eq!(
            saved.history.primary.as_ref().unwrap().accounting_mode,
            mode
        );
        assert_eq!(
            saved
                .summary
                .totals
                .money
                .cost
                .first()
                .map(|m| m.amount_picos.parse::<i64>().unwrap())
                .unwrap_or(0),
            if mode.includes_cost() { 20 } else { 0 }
        );
        assert_eq!(
            saved.summary.totals.wallet_amount_picos.get(),
            if mode.requires_wallet() { 20 } else { 0 }
        );
        assert_eq!(
            super::accounting::native_debits(&fixture, &request_id).await,
            if mode.requires_wallet() {
                vec![-20]
            } else {
                vec![]
            }
        );
        let stored = serde_json::to_vec(&json!({"billing":saved.billing,"accounting_flags":saved.summary.data.accounting_flags})).unwrap();
        assert_ne!(stored, fingerprints[0]);
        mode_fingerprints.push(stored);
    }
    for (index, fingerprint) in mode_fingerprints.iter().enumerate() {
        assert!(
            mode_fingerprints[..index]
                .iter()
                .all(|previous| previous != fingerprint)
        );
    }
    assert_eq!(upstream.requests().await.len(), 8);
    let end_ms = chrono::Utc::now().timestamp_millis();
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("schedule accounting statistics password")
        .await
        .unwrap();
    let page = super::accounting::manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "VALUATION",
        json!({}),
    )
    .await;
    assert_eq!(page["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(super::accounting::statistics_usd(&page), "80");
    let debit = super::accounting::manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({}),
    )
    .await;
    assert_eq!(debit["current"]["summary"]["requests"]["total"], "4");
    assert_eq!(
        debit["current"]["summary"]["money"]["wallet"],
        json!([{"currency":"USD","amount_picos":"40","usd_amount_picos":"40"}])
    );
    assert_eq!(super::accounting::statistics_usd(&debit), "40");
    fixture.close().await;
    upstream.stop().await;
}
