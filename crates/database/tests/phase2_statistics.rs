//! Independent Current29 statistics oracles over facts committed by the native Store.
use cyder_database::{
    TestDatabase,
    statistics::{
        StatisticsOperationsOrder, StatisticsOperationsPage, StatisticsOperationsQuery,
        StatisticsRepository, facts::FactOperationsSnapshot,
    },
    terminal_v22::{TerminalRequestInputV22, TerminalStoreV22},
    test_support::{phase2_source28_postgres as pg, phase2_terminal as fixture},
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
    },
};

fn query(
    view: OperationsView,
    metric: OperationsMoneyMetric,
    order: StatisticsOperationsOrder,
    details: bool,
) -> StatisticsOperationsQuery {
    let range = StatisticsRange {
        start_ms: 0,
        end_ms: 1000,
    };
    StatisticsOperationsQuery {
        plan: OperationsComparisonPlan::for_custom(
            range,
            StatisticsTimezone::parse("UTC").unwrap(),
            range.end_ms,
            OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                money_metric: metric,
                filters: OperationsFilters::default(),
            },
        )
        .unwrap(),
        page: StatisticsOperationsPage {
            limit: 100,
            offset: 0,
        },
        order,
        include_usage_details: details,
    }
}
async fn snapshot(
    db: &TestDatabase,
    view: OperationsView,
    metric: OperationsMoneyMetric,
    order: StatisticsOperationsOrder,
    details: bool,
) -> FactOperationsSnapshot {
    StatisticsRepository::operations_facts_snapshot(
        &db.runtime(),
        query(view, metric, order, details),
    )
    .await
    .unwrap()
}
async fn persist(db: &TestDatabase, value: TerminalRequestInputV22) {
    TerminalStoreV22::persist(
        db,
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
async fn owner_shares(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31000)).await;
    for metric in [
        OperationsMoneyMetric::Valuation,
        OperationsMoneyMetric::Cost,
        OperationsMoneyMetric::WalletDebit,
    ] {
        let root = snapshot(
            &db,
            OperationsView::Request,
            metric,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        let root_totals = &root.current.totals.totals;
        assert_eq!(root_totals.requests.total().unwrap(), 1);
        assert_eq!(root_totals.owner_count, 2);
        assert_eq!(root_totals.valuation.known_usd_picos, 11);
        assert_eq!(root_totals.cost.known_usd_picos, 11);
        assert_eq!(root_totals.wallet_usd.known_usd_picos, 11);
        assert!(!root.usage_details_included);
        assert!(root_totals.quantities.is_empty());
        let split = snapshot(
            &db,
            OperationsView::Component,
            metric,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        assert_eq!(split.models.total, 2);
        assert_eq!(split.models.items[0].group, OperationsGroup::Physical(10));
        assert_eq!(split.models.items[1].group, OperationsGroup::Physical(20));
        assert_eq!(split.current.totals.totals.requests.total().unwrap(), 1);
        for (row, share, requests) in [
            (&split.models.items[0], 10, 1),
            (&split.models.items[1], 1, 0),
        ] {
            assert_eq!(row.current.totals.requests.total().unwrap(), requests);
            assert_eq!(row.current.totals.valuation.known_usd_picos, share);
            assert_eq!(row.current.totals.cost.known_usd_picos, share);
            assert_eq!(row.current.totals.wallet_usd.known_usd_picos, share);
            assert!(row.current.totals.wallet.is_none());
        }
    }
    let diagnostics =
        cyder_database::transform_diagnostics::TransformDiagnosticsRepository::global_summary(
            &db.runtime(),
            0,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(diagnostics.scope_request_count, 1);
    assert_eq!(diagnostics.not_reached_request_count, 1);
    let signals=cyder_database::transform_diagnostics::TransformDiagnosticsRepository::provider_api_signals(&db.runtime(),0,1000).await.unwrap();
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].provider_id, 1);
    assert_eq!(signals[0].scope_request_count, 1);
    // Retained Transform projections still classify the actual native request.
    db.execute_transactional_fixture_batch("INSERT INTO request_transform_segment_projection(request_record_id,segment,highest_outcome) VALUES(31000,'REQUEST','LOSSY'); INSERT INTO request_transform_issue_projection(request_record_id,segment,issue_ordinal,outcome,action,reason_code,failure_origin,occurrence_count) VALUES(31000,'REQUEST',0,'LOSSY','DROP','UNSUPPORTED_TOP_K',NULL,3)").await.unwrap();
    let projected =
        cyder_database::transform_diagnostics::TransformDiagnosticsRepository::global_summary(
            &db.runtime(),
            0,
            1000,
        )
        .await
        .unwrap();
    assert_eq!(projected.classified_request_count, 1);
    assert_eq!(projected.attention_request_count, 1);
    assert_eq!(projected.top_issues.len(), 1);
    assert_eq!(
        projected.top_issues[0].upstream_protocol,
        Some(cyder_domain::enums::UpstreamProtocol::Openai)
    );
    assert_eq!(projected.top_issues[0].affected_request_count, 1);
    assert_eq!(projected.top_issues[0].occurrence_count, 3);
    // The explicit owner-output ranking is the only sort that needs selected billing.
    let detailed = snapshot(
        &db,
        OperationsView::Component,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::OutputTokens,
        true,
    )
    .await;
    assert!(detailed.usage_details_included);
    assert_eq!(detailed.models.total, 2);
    assert_eq!(
        detailed.models.items[0].group,
        OperationsGroup::Physical(10)
    );
    assert_eq!(
        detailed.current.totals.totals.usage.output_images.known_sum,
        1
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn wide_output(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    let output = i64::MAX as u64;
    for record in [31010, 31011] {
        persist(
            &db,
            fixture::input_with_output(record, AccountingMode::CostOnly, None, output),
        )
        .await;
    }
    for view in [OperationsView::Request, OperationsView::Component] {
        let value = snapshot(
            &db,
            view,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::OutputTokens,
            false,
        )
        .await;
        assert_eq!(
            value.current.totals.totals.usage.output_tokens.known_sum,
            2 * output as u128
        );
        assert_eq!(
            value.models.items[0]
                .current
                .totals
                .usage
                .output_tokens
                .known_sum,
            2 * output as u128
        );
        assert_eq!(value.current.totals.totals.requests.total().unwrap(), 2);
        if view == OperationsView::Request {
            assert_eq!(
                value
                    .current
                    .totals
                    .quality
                    .end_to_end_output_rate
                    .output_tokens,
                2 * output as u128
            );
            assert_eq!(
                value
                    .current
                    .totals
                    .quality
                    .end_to_end_output_rate
                    .interval_ms,
                20
            );
            assert_eq!(value.current.totals.quality.output_rate.valid_samples, 0);
        }
        assert_eq!(value.current.totals.totals.valuation.known_usd_picos, 20);
        assert_eq!(value.current.totals.totals.valuation.affected_requests, 2);
        assert_eq!(
            value.current.totals.totals.valuation.request_gaps.unpriced,
            2
        );
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn rates_and_cache(db: TestDatabase) {
    use cyder_domain::{
        enums::*,
        model::BillingScene,
        usage::{v2::*, v22::*},
    };
    fixture::seed(&db, AccountingMode::CostOnly, false).await;
    for (record, status, mode, n, s, e, t, input, cache) in [
        (
            31100,
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            5,
            10,
            100,
            Some(30),
            100,
            Some(0),
        ),
        (
            31101,
            RequestRecordStatus::Success,
            ActualResponseMode::Streaming,
            1,
            20,
            60,
            Some(40),
            50,
            Some(10),
        ),
        (
            31102,
            RequestRecordStatus::Success,
            ActualResponseMode::NonStreaming,
            3,
            5,
            25,
            None,
            20,
            None,
        ),
        (
            31103,
            RequestRecordStatus::Error,
            ActualResponseMode::Streaming,
            9,
            0,
            90,
            Some(10),
            200,
            Some(50),
        ),
        (
            31104,
            RequestRecordStatus::Cancelled,
            ActualResponseMode::NonStreaming,
            2,
            0,
            20,
            None,
            100,
            Some(0),
        ),
    ] {
        let value = fixture::input(record, AccountingMode::CostOnly, None);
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
        for (key, quantity) in [
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    ..TOKEN_INPUT_TOTAL
                },
                Some(input),
            ),
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    ..TOKEN_OUTPUT_STANDARD
                },
                Some(n),
            ),
            (
                UsageQuantityKey {
                    modality: UsageModality::All,
                    cache: UsageCache::Read,
                    ..TOKEN_INPUT_STANDARD
                },
                cache,
            ),
        ] {
            if let Some(quantity) = quantity {
                primary
                    .observe_quantity(
                        key,
                        quantity,
                        UsageQuantitySource::ProviderReported,
                        UsageAccountingRole::Chargeable,
                        UsageObservationSemantics::TerminalAbsolute,
                    )
                    .unwrap();
            }
        }
        primary.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(primary).unwrap();
        let usage =
            normalize_request_usage_v22(&observation.freeze(UsageFactFinality::Final).unwrap())
                .unwrap();
        let mut graph = value.terminal().input().clone();
        graph.artifacts.clear();
        graph.record.status = status;
        graph.record.actual_response_mode = mode;
        graph.record.total_duration_ms = e;
        graph.record.persisted_at = 100 + e;
        graph.record.upstream_outcome = if status == RequestRecordStatus::Success {
            UpstreamOutcome::Succeeded
        } else {
            UpstreamOutcome::Failed
        };
        graph.data.upstream_request_sent_after_ms = Some(s);
        graph.data.first_response_body_after_ms = Some(s);
        graph.data.first_token_after_ms = t;
        graph.data.detail_json.upstream_request_sent_at = Some(100 + s);
        persist(
            &db,
            fixture::rated_input(graph, usage, value.pricing().cloned()),
        )
        .await;
    }
    let value = snapshot(
        &db,
        OperationsView::Request,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::Requests,
        false,
    )
    .await;
    let q = &value.current.totals.quality;
    assert_eq!(
        (
            q.output_rate.output_tokens,
            q.output_rate.interval_ms,
            q.output_rate.valid_samples
        ),
        (4, 70, 1)
    );
    assert_eq!(
        (
            q.end_to_end_output_rate.output_tokens,
            q.end_to_end_output_rate.interval_ms,
            q.end_to_end_output_rate.valid_samples
        ),
        (9, 150, 3)
    );
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../front/tests/fixtures/phase2-statistics-quality.json"
    ))
    .unwrap();
    for (key, rate) in [
        ("generation_output_rate", q.output_rate),
        ("end_to_end_output_rate", q.end_to_end_output_rate),
    ] {
        assert_eq!(golden[key]["output_tokens"], rate.output_tokens.to_string());
        assert_eq!(golden[key]["interval_ms"], rate.interval_ms.to_string());
        assert_eq!(golden[key]["valid_samples"], rate.valid_samples.to_string());
        assert_eq!(
            golden[key]["missing_samples"],
            rate.missing_samples.to_string()
        );
        assert_eq!(
            golden[key]["not_applicable_samples"],
            rate.not_applicable_samples.to_string()
        );
        let ratio = rate.tokens_per_second().unwrap().unwrap();
        assert_eq!(
            golden[key]["tokens_per_second"]["numerator"],
            ratio.numerator.to_string()
        );
        assert_eq!(
            golden[key]["tokens_per_second"]["denominator"],
            ratio.denominator.to_string()
        );
    }
    let u = &value.current.totals.totals.usage;
    assert_eq!(u.output_tokens.known_sum, 20);
    assert_eq!(
        (
            u.cache_ratio.read_tokens,
            u.cache_ratio.total_input_tokens,
            u.cache_ratio.valid_components
        ),
        (60, 450, 4)
    );
    assert_eq!(
        golden["cache_ratio"]["read_tokens"],
        u.cache_ratio.read_tokens.to_string()
    );
    assert_eq!(
        golden["cache_ratio"]["total_input_tokens"],
        u.cache_ratio.total_input_tokens.to_string()
    );
    assert_eq!(
        golden["cache_ratio"]["valid_samples"],
        u.cache_ratio.valid_components.to_string()
    );
    let mut failed = query(
        OperationsView::Request,
        OperationsMoneyMetric::Valuation,
        StatisticsOperationsOrder::Requests,
        false,
    );
    failed.plan.selection.filters.status = Some(RequestRecordStatus::Error);
    let only_failed = StatisticsRepository::operations_facts_snapshot(&db.runtime(), failed)
        .await
        .unwrap();
    assert_eq!(only_failed.current.totals.totals.requests.error, 1);
    assert_eq!(
        only_failed
            .current
            .totals
            .totals
            .usage
            .cache_ratio
            .ratio_parts(),
        Some((50, 200))
    );
    assert_eq!(
        only_failed.current.totals.quality.output_rate.valid_samples,
        0
    );
    assert_eq!(
        only_failed
            .current
            .totals
            .quality
            .end_to_end_output_rate
            .valid_samples,
        0
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn wide_money(db: TestDatabase) {
    use cyder_domain::{
        cost::{
            rate_card::{ChargeTrigger, v2::PriceSelectorV2, v5::*},
            rating::v22::*,
        },
        fx::FxRatio,
        model::BillingScene,
        request_evidence::v22::*,
    };
    let payload = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV5 {
            standard: Some(PriceProfileV5 {
                tier_mode: TierModeV5::None,
                base: PriceBandV5 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV5 {
                        selector: PriceSelectorV2::RequestCount,
                        unit_price: UnitPriceV5::Flat {
                            amount_picos: i64::MAX,
                        },
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    fixture::seed_with_pricing(&db, AccountingMode::CostOnly, false, payload.clone()).await;
    let id = |n| FactIdV22::try_new(n).unwrap();
    let context = FrozenRequestPricingV22::try_new(
        100,
        FrozenOwnerPricingV22::try_new(OwnerPricingDraftV22 {
            model_version_id: id(11),
            billing_profile_version_id: id(31),
            scene: BillingScene::Conversation,
            mode: AccountingMode::CostOnly,
            card: Some(
                FrozenRateCardV5::try_new(id(101), MoneyCurrencyV22::Usd, payload, 1, None, 100)
                    .unwrap(),
            ),
            adjustment: None,
            token_contract: TokenPriceContractV22::WireTotals,
            image_namespaces: ImageSpecNamespacesV22::default(),
            dispatch_issues: vec![],
        })
        .unwrap(),
        None,
        None,
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(7, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    for record in [31200, 31201] {
        let value = fixture::input(record, AccountingMode::CostOnly, None);
        persist(
            &db,
            fixture::rated_input(
                value.terminal().input().clone(),
                value.usage().clone(),
                Some(context.clone()),
            ),
        )
        .await;
    }
    for view in [OperationsView::Request, OperationsView::Component] {
        let value = snapshot(
            &db,
            view,
            OperationsMoneyMetric::Cost,
            StatisticsOperationsOrder::Money,
            false,
        )
        .await;
        assert_eq!(
            value.current.totals.totals.valuation.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(
            value.current.totals.totals.cost.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(
            value.models.items[0].current.totals.cost.known_usd_picos,
            2 * i128::from(i64::MAX)
        );
        assert_eq!(value.current.totals.totals.wallet_usd.known_usd_picos, 0);
    }
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn filters_and_options(db: TestDatabase) {
    use cyder_database::statistics::{
        StatisticsOperationsOptionKind as Kind, StatisticsOperationsOptionsQuery,
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31300)).await;
    persist(
        &db,
        fixture::input(31301, AccountingMode::WalletAndCost, None),
    )
    .await;
    // A selected Provider identity is not proof of an actual upstream call.
    let value = fixture::input(31302, AccountingMode::WalletAndCost, None);
    let mut graph = value.terminal().input().clone();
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
    persist(&db, fixture::rated_input(graph, Default::default(), None)).await;
    let provider = StatisticsRepository::management_facts_providers(&db.runtime(), 0, 1000)
        .await
        .unwrap();
    assert_eq!(provider.len(), 1);
    assert_eq!(provider[0].request_count, 2);
    let mut selected = query(
        OperationsView::Component,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        false,
    );
    selected.plan.selection.filters = OperationsFilters {
        user_id: Some(7),
        primary_model_id: Some(10),
        physical_model_id: Some(20),
        provider_id: Some(1),
        ..Default::default()
    };
    let tool = StatisticsRepository::operations_facts_snapshot(&db.runtime(), selected.clone())
        .await
        .unwrap();
    assert_eq!(tool.current.totals.totals.requests.total().unwrap(), 0);
    assert_eq!(tool.current.totals.totals.owner_count, 1);
    assert_eq!(tool.current.totals.totals.wallet_usd.known_usd_picos, 1);
    assert_eq!(tool.models.total, 1);
    assert_eq!(tool.models.items[0].group, OperationsGroup::Physical(20));
    for (user, provider, view) in [
        (8, 1, OperationsView::Component),
        (7, 99, OperationsView::Component),
        (7, 1, OperationsView::Request),
    ] {
        let mut invalid = selected.clone();
        invalid.plan.selection.filters.user_id = Some(user);
        invalid.plan.selection.filters.provider_id = Some(provider);
        invalid.plan.selection.view = view;
        let empty = StatisticsRepository::operations_facts_snapshot(&db.runtime(), invalid)
            .await
            .unwrap();
        assert_eq!(empty.current.totals.totals.requests.total().unwrap(), 0);
        assert_eq!(empty.current.totals.totals.wallet_usd.known_usd_picos, 0);
        assert_eq!(empty.models.total, 0);
    }
    db.execute_batch("UPDATE api_key SET name='Renamed key',is_enabled=FALSE,revoked_at=200 WHERE id=50; UPDATE model SET current_public_name='new tool' WHERE id=20").await.unwrap();
    for view in [OperationsView::Request, OperationsView::Component] {
        let mut q = query(
            view,
            OperationsMoneyMetric::Valuation,
            StatisticsOperationsOrder::Money,
            false,
        );
        q.page = StatisticsOperationsPage {
            limit: 1,
            offset: 1,
        };
        let page = StatisticsRepository::operations_facts_snapshot(&db.runtime(), q.clone())
            .await
            .unwrap();
        assert_eq!(page.current.totals.totals.requests.total().unwrap(), 3);
        if view == OperationsView::Component {
            assert_eq!(page.models.total, 2);
            assert_eq!(page.models.items.len(), 1);
            assert_eq!(page.models.items[0].group, OperationsGroup::Physical(20));
            assert_eq!(page.models.items[0].name.as_deref(), Some("native-tool"));
        } else {
            assert_eq!(page.models.total, 1);
            assert!(page.models.items.is_empty());
        }
        for kind in [
            Kind::Physical,
            Kind::Key,
            Kind::Provider,
            Kind::User,
            Kind::Primary,
        ] {
            let options = StatisticsRepository::operations_facts_options(
                &db.runtime(),
                StatisticsOperationsOptionsQuery {
                    range: q.plan.current,
                    selection: q.plan.selection,
                    kind,
                    page: StatisticsOperationsPage::default(),
                    search: String::new(),
                },
            )
            .await
            .unwrap();
            let count = if kind == Kind::Physical && view == OperationsView::Component {
                2
            } else {
                1
            };
            assert_eq!(options.total, count, "{kind:?} {view:?}");
            if kind == Kind::Key {
                assert_eq!(options.items[0].name.as_deref(), Some("Renamed key"));
            }
            if kind == Kind::Physical && view == OperationsView::Component {
                assert!(
                    options
                        .items
                        .iter()
                        .any(|o| o.id == 20 && o.name.as_deref() == Some("native-tool"))
                );
            }
        }
    }
    assert!(db.runtime().close_and_drain().await.completed);
}
async fn concurrent_snapshot(db: TestDatabase) {
    use cyder_database::statistics::facts::FactReadBarrier;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    persist(&db, fixture::input_with_tool(31400)).await;
    persist(
        &db,
        fixture::input(31401, AccountingMode::WalletAndCost, None),
    )
    .await;
    let q = query(
        OperationsView::Request,
        OperationsMoneyMetric::WalletDebit,
        StatisticsOperationsOrder::Money,
        false,
    );
    let barrier = FactReadBarrier::default();
    let entered = barrier.clone();
    let runtime = db.runtime();
    let read_query = q.clone();
    let read = tokio::spawn(async move {
        StatisticsRepository::operations_facts_snapshot_with_test_barrier(
            &runtime, read_query, entered,
        )
        .await
        .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    persist(
        &db,
        fixture::input(31402, AccountingMode::WalletAndCost, None),
    )
    .await;
    barrier.release();
    let old = read.await.unwrap();
    assert_eq!(old.current.totals.totals.requests.total().unwrap(), 2);
    assert_eq!(old.lifetime.request_count, 2);
    assert_eq!(old.current.totals.totals.wallet_usd.known_usd_picos, 21);
    assert_eq!(
        old.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        21
    );
    let new = StatisticsRepository::operations_facts_snapshot(&db.runtime(), q)
        .await
        .unwrap();
    assert_eq!(new.current.totals.totals.requests.total().unwrap(), 3);
    assert_eq!(new.lifetime.request_count, 3);
    assert_eq!(
        new.models.items[0]
            .current
            .totals
            .wallet_usd
            .known_usd_picos,
        31
    );
    assert!(db.runtime().close_and_drain().await.completed);
}
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(TestDatabase::new_sqlite_default(concat!(stringify!($sq), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires owned phase2 PostgreSQL17 fixture"]
        async fn $pg() {
            $case(fresh_pg().await).await;
        }
    };
}
paired!(
    sqlite_owner_usd_shares_and_tool_request_counts,
    postgres17_owner_usd_shares_and_tool_request_counts,
    owner_shares
);
paired!(
    sqlite_exact_output_totals_and_rank_cross_i64,
    postgres17_exact_output_totals_and_rank_cross_i64,
    wide_output
);

paired!(
    sqlite_rates_use_success_sums_and_cache_uses_paired_all_status_samples,
    postgres17_rates_use_success_sums_and_cache_uses_paired_all_status_samples,
    rates_and_cache
);
paired!(
    sqlite_money_totals_and_rank_cross_i64,
    postgres17_money_totals_and_rank_cross_i64,
    wide_money
);

paired!(
    sqlite_owner_filters_options_pagination_and_frozen_model_labels,
    postgres17_owner_filters_options_pagination_and_frozen_model_labels,
    filters_and_options
);
paired!(
    sqlite_one_snapshot_survives_concurrent_native_commit,
    postgres17_one_snapshot_survives_concurrent_native_commit,
    concurrent_snapshot
);
