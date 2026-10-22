use cyder_database::{
    TestDatabase,
    operations::{
        OperationsCostQuery, OperationsEvidenceRepository as Evidence, OperationsReadBudget,
        OperationsTerminalQuery,
    },
    terminal_v22::{TerminalRequestInputV22, TerminalStoreV22},
    test_support::{phase2_source28_postgres as pg, phase2_terminal as fixture},
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{v2::PriceSelectorV2, v5::*},
        rating::v22::*,
    },
    model::BillingScene,
    operations::CostGapKind,
    request_evidence::v22::*,
    usage::{v2::*, v22::*},
};
fn price() -> ValidatedPricingPayloadV5 {
    ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![
                        PriceItemV5 {
                            selector: PriceSelectorV2::RequestCount,
                            unit_price: UnitPriceV5::Flat { amount_picos: 10 },
                            charge_trigger: Some(
                                cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched,
                            ),
                        },
                        PriceItemV5 {
                            selector: PriceSelectorV2::Usage {
                                key: TOKEN_INPUT_TOTAL,
                            },
                            unit_price: UnitPriceV5::Flat {
                                amount_picos: 1_000_000,
                            },
                            charge_trigger: None,
                        },
                    ],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap()
}
fn input(id: i64, quantity: Option<u64>, output: u64, tool: bool) -> TerminalRequestInputV22 {
    let template = if tool {
        fixture::input_with_tool(id)
    } else {
        fixture::input(id, AccountingMode::WalletAndCost, None)
    };
    let mut observations = RequestUsageObservation::default();
    let mut primary = UsageComponentObservation::new_all_modality_token_totals(
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "native-terminal",
            "upstream",
        )
        .unwrap(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (key, value) in [
        (
            UsageQuantityKey {
                modality: UsageModality::All,
                ..TOKEN_INPUT_TOTAL
            },
            quantity,
        ),
        (
            UsageQuantityKey {
                modality: UsageModality::All,
                ..TOKEN_OUTPUT_STANDARD
            },
            Some(output),
        ),
    ] {
        if let Some(value) = value {
            primary
                .observe_quantity(
                    key,
                    value,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
    }
    primary.observe_execution();
    primary.observe_terminal();
    observations.add_component(primary).unwrap();
    if tool {
        let mut component = UsageComponentObservation::new(
            UsageComponentIdentity::new(
                2,
                UsageComponentRole::HostedImageTool,
                BillingScene::HostedImageTool,
                1,
                20,
                21,
                "native-tool",
                "tool-upstream",
            )
            .unwrap(),
            UsageProducerProfileV2::HostedImageTool,
        )
        .unwrap();
        for (key, value) in [(IMAGE_OUTPUT_FINAL, 1), (TOKEN_INPUT_STANDARD, 1)] {
            component
                .observe_quantity(
                    key,
                    value,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        component
            .observe_image_result(
                ImageResultIdentity::new("operations-oracle", "image-1").unwrap(),
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                None,
                true,
                true,
            )
            .unwrap();
        component.observe_execution();
        component.observe_terminal();
        observations.add_component(component).unwrap();
    }
    let usage =
        normalize_request_usage_v22(&observations.freeze(UsageFactFinality::Final).unwrap())
            .unwrap();
    let base = template.pricing().unwrap();
    let mut primary = base.primary().draft().clone();
    primary.card = Some(
        FrozenRateCardV5::try_new(
            FactIdV22::try_new(101).unwrap(),
            MoneyCurrencyV22::Usd,
            price(),
            1,
            None,
            100,
        )
        .unwrap(),
    );
    let context = FrozenRequestPricingV22::try_new(
        100,
        FrozenOwnerPricingV22::try_new(primary).unwrap(),
        base.tool().cloned(),
        base.wallet_currency(),
        base.fx(),
    )
    .unwrap();
    let mut graph = template.terminal().input().clone();
    graph.artifacts.clear();
    fixture::rated_input(graph, usage, Some(context))
}
async fn source_oracle(db: TestDatabase) {
    fixture::seed_with_pricing(&db, AccountingMode::WalletAndCost, true, price()).await;
    fixture::seed_tool(&db).await;
    for (id, quantity, output, tool, flags, tool_flags) in [
        (61001, Some(5), 0, false, 0, None),
        (61002, None, 0, false, 2, None),
        (61003, Some(5), 2, false, 1, None),
        (61004, None, 2, true, 3, Some(1)),
    ] {
        let value = input(id, quantity, output, tool);
        assert_eq!(
            value.terminal().input().data.primary_pricing_issue_flags,
            flags
        );
        assert_eq!(
            value
                .terminal()
                .input()
                .tool
                .as_ref()
                .map(|t| t.tool_pricing_issue_flags),
            tool_flags
        );
        TerminalStoreV22::persist(
            &db,
            TerminalRequestInputV22::new(
                value.terminal().clone(),
                value.usage().clone(),
                value.pricing().cloned().map(Box::new),
                None,
                None,
            ),
        )
        .await
        .unwrap();
    }
    // A genuine wallet conversion overflow has zero flags and an actual zero
    // debit, but remains UNSETTLED. A flag scan cannot stand in for settlement.
    db.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'ops-cny','CNY',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000008',0); INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'ops-cny',TRUE,0,1,1); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(62,60,'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','synthetic-key',1); INSERT INTO credit_account VALUES(8,'CNY',0,0,0,0,1); INSERT INTO fx_rate_fact VALUES(501,'USD','CNY',9223372036854775807,1,'MANUAL',NULL,NULL,50)").await.unwrap();
    let value = input(61005, Some(5), 0, false);
    let base = value.pricing().unwrap();
    let fx = FrozenRequestFxV22::try_new(
        FactIdV22::try_new(501).unwrap(),
        cyder_domain::fx::FxRatio::try_new(i64::MAX, 1).unwrap(),
        50,
    )
    .unwrap();
    let pricing = FrozenRequestPricingV22::try_new(
        100,
        base.primary().clone(),
        None,
        Some(MoneyCurrencyV22::Cny),
        fx,
    )
    .unwrap();
    let mut graph = value.terminal().input().clone();
    graph.record.user_id = FactIdV22::try_new(8).unwrap();
    graph.record.api_key_id = FactIdV22::try_new(60).unwrap();
    graph.record.api_key_credential_id = FactIdV22::try_new(62).unwrap();
    let overflow = fixture::rated_input(graph, value.usage().clone(), Some(pricing));
    assert_eq!(
        overflow.terminal().input().data.primary_pricing_issue_flags,
        0
    );
    assert_eq!(
        overflow.terminal().input().data.wallet_amount_picos.get(),
        0
    );
    assert_eq!(
        overflow.terminal().input().data.wallet_settlement_status,
        WalletSettlementStatusV22::Unsettled
    );
    TerminalStoreV22::persist(&db, overflow).await.unwrap();
    let mut graph = input(61006, Some(0), 0, false).terminal().input().clone();
    graph.artifacts.clear();
    graph.record.status = cyder_domain::enums::RequestRecordStatus::Error;
    graph.record.upstream_outcome = cyder_domain::enums::UpstreamOutcome::NotDispatched;
    graph.record.actual_response_mode = cyder_domain::enums::ActualResponseMode::NotFormed;
    graph.record.visibility = cyder_domain::enums::ResponseVisibility::NotVisible;
    graph.record.upstream_http_status = None;
    graph.data.upstream_request_sent_after_ms = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    TerminalStoreV22::persist(&db, fixture::rated_input(graph, Default::default(), None))
        .await
        .unwrap();
    let mut before = vec![];
    for id in 61001..=61006 {
        before.push(
            cyder_database::test_support::phase2_terminal_read::load_terminal(
                &db,
                &uuid::Uuid::from_u128(id as u128).to_string(),
            )
            .await
            .unwrap(),
        );
    }
    let now = 90 * 86_400_000;
    for (category, expected) in [
        (CostGapKind::MissingPrice, vec![61003, 61004]),
        (CostGapKind::UnknownUsage, vec![61002, 61004]),
        (
            CostGapKind::PendingSettlement,
            vec![61002, 61003, 61004, 61005],
        ),
    ] {
        let mut actual = vec![];
        let mut after_id = 0;
        loop {
            let page = Evidence::unresolved_cost(
                &db,
                OperationsCostQuery {
                    category,
                    after_id,
                    now_ms: now,
                    limit: 1,
                },
            )
            .await
            .unwrap();
            actual.extend(page.facts.iter().map(|x| x.record_id));
            if let Some(next) = page.next {
                after_id = next;
            } else {
                break;
            }
        }
        assert_eq!(
            actual, expected,
            "primary/tool gaps count their parent once, including old evidence"
        );
        let full = Evidence::cost_snapshot_with_budget(
            &db,
            category,
            now,
            OperationsReadBudget::default(),
        )
        .await
        .unwrap();
        assert_eq!(full.count, expected.len() as u64);
        assert_eq!(full.oldest_ms, Some(110));
        assert_eq!(
            full.samples.iter().map(|x| x.record_id).collect::<Vec<_>>(),
            expected.iter().copied().take(3).collect::<Vec<_>>()
        );
        let future = Evidence::unresolved_cost(
            &db,
            OperationsCostQuery {
                category,
                after_id: 0,
                now_ms: now + 90 * 86_400_000,
                limit: 500,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            future.facts.iter().map(|x| x.record_id).collect::<Vec<_>>(),
            actual
        );
    }
    for category in [CostGapKind::MissingFx, CostGapKind::PendingProjection] {
        assert!(
            Evidence::unresolved_cost(
                &db,
                OperationsCostQuery {
                    category,
                    after_id: 0,
                    now_ms: now,
                    limit: 1
                }
            )
            .await
            .is_err()
        );
    }
    let terminal = Evidence::terminals(
        &db,
        OperationsTerminalQuery {
            start_ms: 0,
            end_ms: 200,
            after: None,
            limit: 500,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        terminal.facts.len(),
        6,
        "tools never become a second terminal request"
    );
    assert!(terminal.facts.iter().all(|f| f.provider_id == Some(1)));
    assert_eq!(terminal.facts.iter().filter(|f| f.dispatched).count(), 5);
    assert!(
        !terminal
            .facts
            .iter()
            .find(|f| f.cursor.record_id == 61006)
            .unwrap()
            .dispatched
    );
    let cancelled = OperationsReadBudget::default();
    cancelled.cancel();
    assert!(
        Evidence::cost_snapshot_with_budget(&db, CostGapKind::MissingPrice, now, cancelled)
            .await
            .is_err()
    );
    for (i, original) in before.iter().enumerate() {
        let id = uuid::Uuid::from_u128(61001 + i as u128).to_string();
        assert_eq!(
            &cyder_database::test_support::phase2_terminal_read::load_terminal(&db, &id)
                .await
                .unwrap(),
            original
        );
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_operations_flags_parent_union_and_unbounded_history() {
    source_oracle(TestDatabase::new_sqlite_default("phase2-native-operations.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 fixture"]
async fn postgres17_native_operations_flags_parent_union_and_unbounded_history() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    source_oracle(TestDatabase::new_postgres(&url).await).await;
}
