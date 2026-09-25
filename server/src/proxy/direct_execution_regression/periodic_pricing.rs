use super::r_periodic_boundary::{install_periodic_card, profile, schedule_payload};
use super::*;
use cyder_database::{
    catalog_v2::CatalogV2Repository, pricing_schedule::PricingScheduleRepository,
    statistics::StatisticsRepository, terminal_v19::TerminalStoreV19,
};
use cyder_domain::cost::accounting::CostAttribution;
use cyder_domain::cost::rate_card::{
    CurrencyCode,
    v2::RateCardRootV2,
    v3::{
        PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3,
        ScheduledPricingV3, ValidatedPricingPayloadV3,
    },
};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    sql_types::{BigInt, Binary},
};

#[derive(QueryableByName)]
struct StoredEvidence {
    #[diesel(sql_type = Binary)]
    fingerprint: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    debit_count: i64,
    #[diesel(sql_type = BigInt)]
    debit_amount_picos: i64,
}

#[derive(QueryableByName)]
struct StoredFingerprint {
    #[diesel(sql_type = Binary)]
    fingerprint: Vec<u8>,
}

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
        .assert_v19(request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let record = QueryV2Repository::get_request(fixture.database(), request_id.to_owned())
        .await
        .unwrap();
    let components = QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(components.len(), 1);
    let component = &components[0];
    assert_eq!(component.rate_card_id, Some(card_id));
    assert_eq!(component.rate_card_version_id, Some(card_version_id));
    assert_eq!(component.rate_card_schema_version, Some(3));
    assert_eq!(component.source_amount_picos, Some(amount_picos));
    let schedule = component
        .schedule
        .as_ref()
        .expect("persisted schedule reference");
    assert_eq!(schedule.schedule_id, schedule_id);
    assert_eq!(schedule.version_id, schedule_version_id);
    assert_eq!(schedule.digest, schedule_digest);
    assert_eq!(schedule.matched, matched);
    let lines = QueryV2Repository::load_cost_lines(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(
        (
            lines[0].quantity,
            lines[0].unit_amount_picos,
            lines[0].amount_picos
        ),
        (1, amount_picos, amount_picos)
    );
    let settlement =
        QueryV2Repository::load_credit_settlement(fixture.database(), record.record_id)
            .await
            .unwrap()
            .expect("settlement");
    assert_eq!(settlement.status, "PARTIALLY_SETTLED", "{settlement:?}");
    assert_eq!(settlement.converted_amount_picos, Some(amount_picos));
    assert_eq!(settlement.components.len(), 1);
    assert_eq!(
        settlement.components[0].source_amount_picos,
        Some(amount_picos)
    );
    assert_eq!(
        settlement.components[0].issue_code.as_deref(),
        Some("UNRATED_COMPONENT")
    );
    let mut connection = SqliteConnection::establish(fixture.database.database_url()).unwrap();
    let evidence = diesel::sql_query("SELECT f.input_fingerprint AS fingerprint, (SELECT COUNT(*) FROM credit_transaction WHERE request_record_id=? AND kind='COST_DEBIT') AS debit_count, (SELECT amount_picos FROM credit_transaction WHERE request_record_id=? AND kind='COST_DEBIT') AS debit_amount_picos FROM cost_fact f WHERE f.request_record_id=?")
        .bind::<BigInt, _>(record.record_id)
        .bind::<BigInt, _>(record.record_id)
        .bind::<BigInt, _>(record.record_id)
        .get_result::<StoredEvidence>(&mut connection).unwrap();
    assert_eq!(evidence.debit_count, 1);
    assert_eq!(evidence.debit_amount_picos, -amount_picos);
    evidence.fingerprint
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
    let pricing = ValidatedPricingPayloadV3::try_new(
        BillingScene::Conversation,
        PricingPayloadV3 {
            standard: None,
            scheduled: Some(ScheduledPricingV3 {
                default_profile: profile(40),
                alternate_profile: profile(50),
                schedule_id,
            }),
        },
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card_v3(
        runtime,
        RateCardAggregateMixed {
            root: RateCardRootV2 {
                id: second_card_id,
                name_key: "route-periodic-card-second".into(),
                name: "Route periodic card second".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            current_version_id: second_card_version_id,
            versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                id: second_card_version_id,
                rate_card_id: second_card_id,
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
    let first_card = CatalogV2Repository::get_rate_card_mixed(runtime, first_card_id, 10)
        .await
        .unwrap();
    let second_card = CatalogV2Repository::get_rate_card_mixed(runtime, second_card_id, 10)
        .await
        .unwrap();
    let first_card_version_id = first_card.current_version_id;
    let first_card_digest = first_card.versions[0].payload_hash();
    let second_card_digest = second_card.versions[0].payload_hash();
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
        CatalogV2Repository::get_rate_card_mixed(runtime, first_card_id, 10)
            .await
            .unwrap()
            .versions[0]
            .payload_hash(),
        first_card_digest
    );
    assert_eq!(
        CatalogV2Repository::get_rate_card_mixed(runtime, second_card_id, 10)
            .await
            .unwrap()
            .versions[0]
            .payload_hash(),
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
        let record = QueryV2Repository::get_request(fixture.database(), request_id)
            .await
            .unwrap();
        last_prior_received_at = last_prior_received_at.max(record.received_at);
    }
    let legacy =
        CatalogV2Repository::check_legacy_schedules(runtime, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap();
    assert!(legacy.scan_complete);
    assert_eq!(legacy.rate_card_count, 2);
    assert_eq!(legacy.version_count, 2);
    assert!(legacy.details.is_empty());
    assert!(legacy.configuration_transition_ready);

    let start_ms = last_prior_received_at + 1;
    let mut connection = SqliteConnection::establish(fixture.database.database_url()).unwrap();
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
            .assert_v19(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
        let record = QueryV2Repository::get_request(fixture.database(), request_id.clone())
            .await
            .unwrap();
        let components =
            QueryV2Repository::load_cost_components(fixture.database(), record.record_id)
                .await
                .unwrap();
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].source_amount_picos, Some(20));
        assert_eq!(components[0].rate_card_id, Some(first_card_id));
        assert_eq!(
            components[0].rate_card_version_id,
            Some(first_card_version_id)
        );
        assert_eq!(components[0].rate_card_schema_version, Some(3));
        let schedule = components[0].schedule.as_ref().unwrap();
        assert_eq!(schedule.version_id, second_schedule_version_id);
        assert_eq!(schedule.digest, second_schedule_digest);
        assert!(!schedule.matched);
        assert_eq!(components[0].wallet_debit_enabled, mode.requires_wallet());
        assert_eq!(
            components[0].cost_attribution,
            if mode.includes_cost() {
                CostAttribution::Included
            } else {
                CostAttribution::Excluded
            }
        );
        let summary = TerminalStoreV19::load_summary(fixture.database(), request_id)
            .await
            .unwrap();
        assert_eq!(summary.debit_count, i64::from(mode.requires_wallet()));
        let stored = diesel::sql_query(
            "SELECT input_fingerprint AS fingerprint FROM cost_fact WHERE request_record_id=?",
        )
        .bind::<BigInt, _>(record.record_id)
        .get_result::<StoredFingerprint>(&mut connection)
        .unwrap();
        assert_ne!(stored.fingerprint, fingerprints[0]);
        mode_fingerprints.push(stored.fingerprint);
    }
    for (index, fingerprint) in mode_fingerprints.iter().enumerate() {
        assert!(
            mode_fingerprints[..index]
                .iter()
                .all(|previous| previous != fingerprint)
        );
    }
    assert_eq!(upstream.requests().await.len(), 8);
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
        .bootstrap("schedule accounting statistics password")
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
    assert_eq!(page["request"]["total_count"], 4);
    assert_eq!(page["money"]["totals"]["known_usd_picos"], "80");
    let debit = super::accounting::manager_usage(
        &fixture,
        &tokens.access_token,
        start_ms,
        end_ms,
        "WALLET_DEBIT",
        json!({"wallet":"DEBIT"}),
    )
    .await;
    assert_eq!(debit["request"]["total_count"], 2);
    assert_eq!(debit["money"]["totals"]["known_usd_picos"], "40");
    fixture.close().await;
    upstream.stop().await;
}
